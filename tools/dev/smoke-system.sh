#!/usr/bin/env bash
# Tests of crates/nexus-system.
#   tools/dev/smoke-system.sh              fake services and a real PipeWire in a container
#   tools/dev/smoke-system.sh audio idle   only those
#   tools/dev/smoke-system.sh vm           real NetworkManager and virtual radios in QEMU
# Nothing here touches the host's network, Bluetooth or sound.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
export NEXUS_TARGET_VOLUME="${NEXUS_TARGET_VOLUME:-nexusos-target-system}"

if [[ "${1:-}" == vm ]]; then
  shift
  exec python3 "$root/crates/nexus-system/tests/smoke/vm.py" "$@"
fi

"$root/tools/dev/run.sh" cargo build -j4 -p nexus-system
docker build -q -t nexusos-system-test - >/dev/null <<'DOCKER'
FROM nexusos-dev
RUN apt-get update && apt-get install -y --no-install-recommends \
    python3-dbusmock python3-dbus python3-gi gir1.2-glib-2.0 pipewire pipewire-pulse wireplumber pulseaudio-utils vorbis-tools \
 && rm -rf /var/lib/apt/lists/*
DOCKER
exec docker run --rm --init --memory 4g --cpus 4 \
  -v "$root":/src:ro -v "$NEXUS_TARGET_VOLUME":/target -e NEXUS_LOG_TAIL nexusos-system-test \
  python3 -B /src/crates/nexus-system/tests/smoke/container.py "$@"
