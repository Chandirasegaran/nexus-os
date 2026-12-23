#!/usr/bin/env bash
# Run a command inside the Debian 13 build container, for example:
#   tools/dev/run.sh cargo test --workspace
# Build output goes to a Docker volume, not into the repository.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
docker image inspect nexusos-dev >/dev/null 2>&1 || docker build -t nexusos-dev "$root/tools/dev"
gpu=()
[[ -n "${NEXUS_GPU:-}" && -e /dev/dri ]] && gpu=(--device /dev/dri)
exec docker run --rm --init "${gpu[@]}" --memory 6g --cpus 12 \
  -v "$root":/src -v "${NEXUS_TARGET_VOLUME:-nexusos-target}":/target -v nexusos-registry:/opt/cargo/registry \
  -e CARGO_TARGET_DIR=/target -e CARGO_BUILD_JOBS=8 nexusos-dev "$@"
