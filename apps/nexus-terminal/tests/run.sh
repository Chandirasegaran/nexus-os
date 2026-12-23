#!/usr/bin/env bash
# Run a command in the terminal test image with the same mounts as
# tools/dev/run.sh. Build first:
#   tools/dev/run.sh cargo build --release -p nexus-terminal -p nexus-comp -p nexus-ipc
set -euo pipefail
root="$(cd "$(dirname "$0")/../../.." && pwd)"
docker image inspect nexusos-terminal-test >/dev/null 2>&1 ||
    docker build -t nexusos-terminal-test "$root/apps/nexus-terminal/tests"
exec docker run --rm --init --memory 6g --cpus 8 \
    -v "$root":/src -v "${NEXUS_TARGET_VOLUME:-nexusos-target}":/target \
    -e CARGO_TARGET_DIR=/target -w /src nexusos-terminal-test "$@"
