#!/usr/bin/env bash
# Opt-in clean APT lifecycle only, with no installation on the machine runner.
set -euo pipefail
export LC_ALL=C
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
cd "$root"
commit=$(git rev-parse HEAD)
[[ ${CIRCLECI:-} == true && ${CIRCLE_BRANCH:-} == feat/pira-alpha-compare &&
   ${CIRCLE_SHA1:-} == "$commit" && $(dpkg --print-architecture) == amd64 ]] ||
  { echo 'Expected the exact experimental CircleCI Ubuntu amd64 checkout.' >&2; exit 1; }
[[ $# == 1 ]] || { echo 'Supply the independently verified candidate bundle.' >&2; exit 1; }
candidate=$(realpath -- "$1")
bash scripts/ci/verify-linux-install.sh review "$candidate" "$commit"
image=public.ecr.aws/docker/library/ubuntu@sha256:b7521181b30c566b297c6b60a0a59124213353c05552c67c76285ffef2866486
# Pira's fixture is created inside the container. The only host inputs are
# read-only CI source and artifacts; no home, host devices or credentials.
env -u DOCKER_CONTEXT -u DOCKER_HOST docker --host unix:///var/run/docker.sock \
  run --rm --platform linux/amd64 \
  --env PIRA_TEST_DISPOSABLE=1 --env DEBIAN_FRONTEND=noninteractive \
  --mount "type=bind,source=$root,target=/pira-source,readonly" \
  --mount "type=bind,source=$candidate,target=/candidate,readonly" "$image" \
  bash -euc '
    apt-get update
    apt-get -y --no-install-recommends install python3
    bash /pira-source/scripts/ci/verify-linux-install.sh accept /candidate "$1"
  ' -- "$commit"
