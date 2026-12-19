#!/usr/bin/env bash
# Use only inside the opt-in CircleCI experiment, never on a user's machine.
set -euo pipefail
umask 077
export LC_ALL=C
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
root=$PWD
phase=${1:?produce or consume}
space=${2:?workspace folder}
commit=$(git rev-parse HEAD)
[[ ${CIRCLE_SHA1:-} == "$commit" ]]
[[ ${CIRCLE_WORKFLOW_ID:-} =~ ^[0-9a-f-]{36}$ ]]
base="$space/$CIRCLE_WORKFLOW_ID/$commit"
python3 scripts/ci/verify-public-docs.py tree HEAD

case "$phase" in
  produce)
    [[ ${CIRCLE_BUILD_NUM:-} =~ ^[0-9]+$ ]]
    dir="$base/$CIRCLE_BUILD_NUM"
    mkdir -p "$base"
    mkdir -- "$dir"
    dir=$(realpath -- "$dir")
    export PATH="$HOME/.cargo/bin:$PATH"
    export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
    sudo apt-get install -y --no-install-recommends zstd
    bash scripts/ci/circle-rust.sh package
    lock=$(git show "$commit:Cargo.lock" | sha256sum)
    lock=${lock%% *}
    printf '%s  Cargo.lock\n' "$lock" | sha256sum --strict --check
    PIRA_PROFILE=release bash scripts/package-linux.sh "$dir"
    printf 'commit=%s\narchitecture=%s\nprofile=release\nrust=%s\ncargo_lock_sha256=%s\n' \
      "$commit" "$(dpkg --print-architecture)" "$(rustc --version)" "$lock" > "$dir/BUILD-INFO.txt"
    source_stage=$(mktemp -d)
    trap 'rm -rf -- "$source_stage"' EXIT
    git archive --format=tar --prefix=pira-source/ "$commit" | tar -xf - -C "$source_stage"
    (
      cd "$source_stage/pira-source"
      mkdir -p .cargo
      [[ ! -e .cargo/config.toml && ! -e .cargo/config ]]
      cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml
      cargo metadata --offline --locked --format-version 1 >/dev/null
      cd "$source_stage"
      epoch=$(git -C "$root" log -1 --format=%ct "$commit")
      tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$epoch" -cf - pira-source |
        zstd -T1 -q -o "$dir/Pira-Source.tar.zst"
    )
    (cd "$dir"; sha256sum BUILD-INFO.txt Pira-Source.tar.zst >> SHA256SUMS)
    zstd -dc -- "$dir/Pira-Source.tar.zst" | python3 scripts/ci/verify-public-docs.py archive
    bash scripts/ci/verify-linux-inventory.sh "$dir" "$commit"
    ;;
  consume)
    shopt -s nullglob dotglob
    attempts=("$base"/*)
    [[ ${#attempts[@]} == 1 && -d ${attempts[0]} && ! -L ${attempts[0]} ]] ||
      { echo 'Expected exactly one producer for this workflow and commit' >&2; exit 1; }
    dir=${attempts[0]}
    [[ ${dir##*/} =~ ^[0-9]+$ ]]
    bash scripts/ci/verify-linux-inventory.sh "$dir" "$commit"
    python3 scripts/release/deb_control.py "$dir"/*.deb
    bash scripts/ci/linux-deps.sh consumer "$dir"
    sudo apt-get install -y --no-install-recommends zstd
    zstd -dc -- "$dir/Pira-Source.tar.zst" | python3 scripts/ci/verify-public-docs.py archive
    python3 scripts/ci/test-verify-linux-installed-payload.py
    bash scripts/ci/verify-linux-install.sh review "$dir" "$commit"
    bash scripts/ci/verify-linux-package.sh "$dir" "$commit"
    install -d -m 0700 /tmp/pira-verified-debian
    cp -- "$dir"/* /tmp/pira-verified-debian/
    printf '%s\n' 'Unsigned bundle verified and launched without installing it.'
    ;;
  *) exit 2 ;;
esac
