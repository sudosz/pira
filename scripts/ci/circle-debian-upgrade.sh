#!/usr/bin/env bash
# Opt-in CircleCI rehearsal only. No package is installed on the runner host.
set -euo pipefail
export LC_ALL=C
umask 077
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"
baseline_commit=18d494e94383f20da79896a98be2db9a0db83887
baseline_version=0.1.0-alpha.1
candidate_commit=$(git rev-parse HEAD)
candidate=$(realpath -- "${1:?expected independently verified candidate bundle}")
[[ ${CIRCLECI:-} == true && ${CIRCLE_BRANCH:-} == feat/pira-alpha-compare &&
   ${CIRCLE_SHA1:-} == "$candidate_commit" && $(dpkg --print-architecture) == amd64 ]] ||
  { echo 'Expected the exact experimental CircleCI Ubuntu amd64 checkout.' >&2; exit 1; }
image=public.ecr.aws/docker/library/ubuntu@sha256:b7521181b30c566b297c6b60a0a59124213353c05552c67c76285ffef2866486
work=$(mktemp -d -- /tmp/pira-ci-upgrade.XXXXXX)
trap 'rm -rf -- "$work"' EXIT
bash scripts/ci/verify-linux-install.sh review "$candidate" "$candidate_commit"
# Refuse same-version or older builds before spending time rebuilding.
candidate_version=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\([^"]*\)"$/\1/p' Cargo.toml)
dpkg --compare-versions "${baseline_version/-alpha./~alpha.}" lt "${candidate_version/-alpha./~alpha.}" ||
  { echo 'Candidate is not a newer Debian version.' >&2; exit 1; }
git merge-base --is-ancestor "$baseline_commit" "$candidate_commit"
# The consumer has only runtime libraries. Rebuilding the pinned baseline
# also needs the same development headers installed by the producer job.
bash scripts/ci/linux-deps.sh package
pkg-config --exists fontconfig
mkdir "$work/baseline-source" "$work/baseline-out"
git archive --format=tar "$baseline_commit" | tar -xf - -C "$work/baseline-source"
(
  export PATH="$HOME/.cargo/bin:$PATH"
  export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2
  unset CARGO_TARGET_DIR
  bash "$work/baseline-source/scripts/ci/circle-rust.sh" package
  export SOURCE_DATE_EPOCH
  SOURCE_DATE_EPOCH=$(git log -1 --format=%ct "$baseline_commit")
  PIRA_PROFILE=release bash "$work/baseline-source/scripts/package-linux.sh" "$work/baseline-out"
)
file="pira-$baseline_version-linux-amd64.deb"
baseline="$work/baseline-out/$file"
python3 scripts/release/deb_control.py "$baseline"
# The payload verifier compares packaged notices with its own checkout.
# Review the old package against the old source, not this candidate's docs.
python3 "$work/baseline-source/scripts/ci/verify-linux-payload.py" \
  "$baseline" "$work/baseline-out/${file%.deb}.tar.gz"
pin=$(sha256sum < "$baseline")
pin=${pin%% *}
printf 'Rebuilt baseline commit %s, Debian %s, SHA-256 %s.\n' "$baseline_commit" "${baseline_version/-alpha./~alpha.}" "$pin"
# No bind-mounted user home, devices, Docker socket, token, or credentials.
docker run --rm --platform linux/amd64 --env PIRA_TEST_DISPOSABLE=1 \
  --mount "type=bind,source=$root,target=/pira-source,readonly" \
  --mount "type=bind,source=$baseline,target=/inputs/baseline.deb,readonly" \
  --mount "type=bind,source=$candidate,target=/candidate,readonly" "$image" \
  bash -euc 'export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get -y --no-install-recommends install python3
    bash /pira-source/scripts/ci/verify-linux-upgrade.sh accept /inputs/baseline.deb "$1" /candidate "$2"' \
  -- "$pin" "$candidate_commit"
