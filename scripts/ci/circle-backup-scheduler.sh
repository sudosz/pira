#!/usr/bin/env bash
# Opt-in outer CircleCI VM only. Never run on Zeus or a user workstation.
set -euo pipefail
umask 077
export LC_ALL=C TZ=UTC
fail() { printf '%s\n' "$*" >&2; exit 1; }

[[ ${CIRCLECI:-} == true && ${CIRCLE_JOB:-} == verify-unsigned-debian &&
   ${CIRCLE_BRANCH:-} == feat/pira-alpha-compare && $EUID != 0 &&
   ${CIRCLE_SHA1:-} =~ ^[0-9a-f]{40}$ && ${CIRCLE_WORKFLOW_ID:-} =~ ^[0-9a-f-]{36}$ &&
   ! -e /.dockerenv && ! -e /run/.containerenv &&
   $(cat /proc/1/comm) == systemd ]] || fail 'Requires the disposable Debian verifier VM.'
grep -Fxq 'ID=ubuntu' /etc/os-release && grep -Fxq 'VERSION_ID="24.04"' /etc/os-release ||
    fail 'Expected Ubuntu 24.04.'
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
[[ $(git rev-parse HEAD) == "$CIRCLE_SHA1" ]] || fail 'Checkout does not match the pipeline revision.'
bundle=/tmp/pira-verified-debian
[[ -d $bundle && -O $bundle && ! -L $bundle ]]
bash scripts/ci/verify-linux-inventory.sh "$bundle" "$CIRCLE_SHA1"
sudo -n apt-get -o Acquire::Retries=0 -o Acquire::http::Timeout=15 -o Acquire::https::Timeout=15 \
    install -y --no-install-recommends dbus-user-session restic

work=$(mktemp -d -- /tmp/pira-ci-backup.XXXXXXXX)
created=no
fixture_user="piraci${work##*.}"
fixture_uid=
cleanup() {
    local rc=$?
    trap - EXIT
    if [[ $created == yes ]]; then
        if [[ $fixture_uid =~ ^[0-9]+$ ]]; then
            sudo -n systemctl stop "user@$fixture_uid.service" || rc=1
            sudo -n systemctl stop "user-runtime-dir@$fixture_uid.service" || rc=1
        fi
        sudo -n userdel "$fixture_user" || rc=1
    fi
    # Delete only the private directory generated above on the disposable VM.
    sudo -n rm -rf -- "$work" || rc=1
    exit "$rc"
}
trap cleanup EXIT
trap 'exit 124' TERM
trap 'exit 130' INT

# Do not install the package or execute it as root. The fixture user cannot
# change the verified binary or its parent directories.
shopt -s nullglob
debs=("$bundle"/*.deb)
[[ ${#debs[@]} == 1 ]]
dpkg-deb --extract "${debs[0]}" "$work/deb"
[[ -f $work/deb/usr/bin/pira && ! -L $work/deb/usr/bin/pira ]]
digest=$(sha256sum -- "$work/deb/usr/bin/pira")
digest=${digest%% *}
install -m 0555 -- "$work/deb/usr/bin/pira" "$work/pira"
rm -rf -- "$work/deb"
chmod 0711 "$work"
getent passwd "$fixture_user" >/dev/null && fail 'Fixture account already exists.'
home=$work/home
sudo -n useradd --user-group --no-log-init --no-create-home --home-dir "$home" \
    --shell /usr/sbin/nologin "$fixture_user"
created=yes
fixture_uid=$(id -u "$fixture_user")
[[ $fixture_uid =~ ^[0-9]+$ && $fixture_uid != 0 && $fixture_uid != "$EUID" ]]
sudo -n install -d -m 0700 -o "$fixture_user" -g "$fixture_user" "$home"
runtime=/run/user/$fixture_uid
manager=user@$fixture_uid.service
sudo -n systemctl start "$manager"

as_fixture() {
    sudo -n -u "$fixture_user" -H -- env -i HOME="$home" USER="$fixture_user" LOGNAME="$fixture_user" \
        XDG_RUNTIME_DIR="$runtime" DBUS_SESSION_BUS_ADDRESS="unix:path=$runtime/bus" \
        PATH=/usr/local/bin:/usr/bin:/bin LC_ALL=C TZ=UTC "$@"
}
ctl() { as_fixture systemctl --user "$@"; }
wait_bus() {
    for ((i=0;i<20;i++)); do
        if as_fixture test -S "$runtime/bus" && ctl show-environment >/dev/null; then return; fi
        sleep 1
    done
    fail 'Could not reach the disposable user manager.'
}
wait_bus
[[ $(as_fixture id -u) == "$fixture_uid" ]]
hash_copy=$(as_fixture sha256sum -- "$work/pira")
[[ ${hash_copy%% *} == "$digest" ]]
printf 'commit=%s cli_sha256=%s\n' "$CIRCLE_SHA1" "$digest"
systemd --version | sed -n '1p'
as_fixture restic version

source_dir=$home/source
repository=$home/repo
password=$home/fixture-password
units=$home/.config/systemd/user
timer=pira-local-backup.timer
service=pira-local-backup.service
as_fixture install -d -m 0700 "$source_dir" "$repository" "$units"
printf 'pira scheduler fixture\n' | as_fixture tee "$source_dir/payload.txt" >/dev/null
# Read the inherited pipe rather than reopening /dev/stdin as a different UID.
printf 'disposable fixture only\n' | as_fixture bash -c 'umask 077; cat > "$1"' _ "$password"
[[ $(as_fixture stat -c %a -- "$password") == 600 ]]
backup() { as_fixture "$work/pira" backup --repository "$repository" --password-file "$password" "$@"; }
backup init >/dev/null
pin=$(as_fixture "$work/pira" backup-fingerprint --repository "$repository" | jq -er .fingerprint)
backup list | jq -e '(. // []) | length == 0' >/dev/null
choose_slot() { echo "$(( (($(date +%s) + 104) / 60) * 60 ))"; }
write_units() {
    local at report
    at=$(date -u -d "@$1" +%H:%M)
    report=$(as_fixture "$work/pira" backup-schedule-systemd --pira "$work/pira" \
        --source "$source_dir" --repository "$repository" --password-file "$password" \
        --at "$at" --utc-offset +00:00 --expect-repository-fingerprint "$pin")
    jq -e '.configured == false and .repository_guarded_at_runtime == true and
           .start_window_seconds == 120 and
           ([.files[].name] == ["pira-local-backup.service", "pira-local-backup.timer"])' \
        <<<"$report" >/dev/null
    jq -er '.files[0].contents' <<<"$report" | as_fixture tee "$units/$service" >/dev/null
    jq -er '.files[1].contents' <<<"$report" | as_fixture tee "$units/$timer" >/dev/null
    ctl daemon-reload
}

first=$(choose_slot)
write_units "$first"
ctl enable --now "$timer"
[[ $(date +%s) -lt $first ]]
printf 'Waiting for natural OnCalendar activation at %s.\n' "$(date -u -d "@$first" +%FT%TZ)"
while [[ $(date +%s) -lt $((first + 28)) ]]; do
    trigger=$(ctl show "$timer" -p LastTriggerUSec --value)
    if [[ -n $trigger && $trigger != n/a ]]; then
        active=$(ctl show "$service" -p ActiveState --value)
        [[ $active != failed ]] || fail 'The timer started a failed backup.'
        if [[ $active == inactive ]]; then
            # During activation the timer update may race with service startup.
            # Require the actual successful process, not just inactive status.
            result=$(ctl show "$service" -p Result --value)
            code=$(ctl show "$service" -p ExecMainCode --value)
            status=$(ctl show "$service" -p ExecMainStatus --value)
            [[ $result != success || $code != 1 || $status != 0 ]] || break
        fi
    fi
    sleep 1
done
[[ ${result:-} == success && ${code:-} == 1 && ${status:-} == 0 ]] || fail 'No successful timer-driven backup.'
trigger_epoch=$(date -u -d "$trigger" +%s)
(( trigger_epoch >= first && trigger_epoch < first + 28 )) || fail 'Unexpected timer occurrence.'
snapshot=$(backup list | jq -er 'if length == 1 then .[0].id else error("Expected one snapshot") end')
[[ $snapshot =~ ^[0-9a-f]{64}$ ]]
backup restore "$snapshot" "$home/restored" >/dev/null
restored=$(as_fixture find "$home/restored" -type f -name payload.txt)
[[ $restored == "$home/restored/"* && $restored != *$'\n'* ]]
as_fixture cmp -- "$source_dir/payload.txt" "$restored"
printf 'Scheduled backup restored exact bytes; expected=%s actual=%s.\n' "$first" "$trigger_epoch"

# Move this disposable timer to a near-future slot, disable and stop it,
# then restart the user manager. Do not equate disablement with stopping.
ctl stop "$timer"
second=$(choose_slot)
write_units "$second"
ctl enable --now "$timer"
[[ $(ctl is-active "$timer") == active ]]
ctl disable --now "$timer"
[[ $(ctl is-active "$timer" || :) == inactive ]]
[[ $(ctl is-enabled "$timer" || :) == disabled ]]
[[ $(date +%s) -lt $second ]]
sudo -n systemctl restart "$manager"
wait_bus
[[ $(ctl is-active "$timer" || :) == inactive ]]
[[ $(ctl is-enabled "$timer" || :) == disabled ]]
printf 'Waiting past the disabled timer occurrence at %s.\n' "$(date -u -d "@$second" +%FT%TZ)"
while [[ $(date +%s) -lt $((second + 8)) ]]; do sleep 1; done
[[ $(ctl is-active "$timer" || :) == inactive ]]
[[ $(ctl show "$timer" -p LastTriggerUSec --value) =~ ^(n/a)?$ ]]
backup list | jq -e --arg snapshot "$snapshot" 'length == 1 and .[0].id == $snapshot' >/dev/null
as_fixture rm -- "$units/$timer" "$units/$service"
ctl daemon-reload
[[ $(ctl show "$timer" -p LoadState --value) == not-found ]]
[[ $(ctl show "$service" -p LoadState --value) == not-found ]]
[[ $(as_fixture find "$units" -type l -name "$timer" -print -quit) == "" ]]
printf 'Disabled timer stayed inactive through restart and the next due slot; files and links removed.\n'
