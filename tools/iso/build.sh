#!/usr/bin/env bash
# Build nexusos-<version>-amd64.iso (BIOS and UEFI, Secure Boot capable).
#   tools/iso/build.sh [--bins DIR] [--out DIR]
# --bins DIR  install every DIR/nexus-* program into /usr/bin
# --out DIR   where the finished ISO goes. Default: $NEXUS_ISO_DIR, or else
#             ../build/iso next to the repository.
# The root filesystem and squashfs are made in the Docker volume "nexusos-iso",
# which keeps Linux ownership and permissions. No root and no --privileged.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
bins="" out="${NEXUS_ISO_DIR:-$root/../build/iso}"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --bins) bins="$(cd "$2" && pwd)"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    *) echo "usage: $0 [--bins DIR] [--out DIR]" >&2; exit 2 ;;
  esac
done
version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' "$root/Cargo.toml")"
version="${version:-0.0.0}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
docker build -q -t nexusos-iso-builder "$root/tools/iso" >/dev/null
# SYS_ADMIN and unconfined profiles: mmdebstrap mounts /proc inside the new root.
args=(--rm --init --memory 3g ${NEXUS_CPUS:+--cpus "$NEXUS_CPUS"}
  --cap-add SYS_ADMIN --security-opt apparmor=unconfined --security-opt seccomp=unconfined
  -v "$root/distro":/src/distro:ro
  -v "$root/config":/src/config:ro
  -v "$root/assets":/src/assets:ro
  -v "$root/apps/nexus-terminal/data":/src/apps/nexus-terminal/data:ro
  -v "$root/apps/nexus-calc/data":/src/apps/nexus-calc/data:ro
  -v "$root/apps/nexus-snip/data":/src/apps/nexus-snip/data:ro
  -v "$root/apps/nexus-edit/data":/src/apps/nexus-edit/data:ro
  -v "$root/apps/nexus-photos/data":/src/apps/nexus-photos/data:ro
  -v "$root/apps/nexus-weather/data":/src/apps/nexus-weather/data:ro
  -v "$root/crates/nexus-forecast/data":/src/crates/nexus-forecast/data:ro
  -v "$root/apps/nexus-music/data":/src/apps/nexus-music/data:ro
  -v "$root/apps/nexus-calendar/data":/src/apps/nexus-calendar/data:ro
  -v "$root/apps/nexus-clock/data":/src/apps/nexus-clock/data:ro
  -v "$root/crates/nexus-agenda/data":/src/crates/nexus-agenda/data:ro
  -v "$root/apps/nexus-tasks/data":/src/apps/nexus-tasks/data:ro
  -v "$root/crates/nexus-admin/data":/src/crates/nexus-admin/data:ro
  -v "$root/apps/nexus-settings/data":/src/apps/nexus-settings/data:ro
  -v "$root/apps/nexus-setup/data":/src/apps/nexus-setup/data:ro
  -v "$root/crates/nexus-portal/data":/src/crates/nexus-portal/data:ro
  -v "$root/apps/nexus-files/data":/src/apps/nexus-files/data:ro
  -v "$root/apps/nexus-archive/data":/src/apps/nexus-archive/data:ro
  -v "$root/tools/iso":/src/tools/iso:ro
  -v nexusos-iso:/build
  -e VERSION="$version")
[[ -n "$bins" ]] && args+=(-v "$bins":/bins:ro)
docker run "${args[@]}" nexusos-iso-builder bash /src/tools/iso/build-inside.sh
name="nexusos-$version-amd64.iso"
# Stream it out: works with rootless and rootful Docker, and you own the file.
docker run --rm -v nexusos-iso:/build:ro nexusos-iso-builder cat "/build/$name" >"$out/$name.part"
mv "$out/$name.part" "$out/$name"
# Keep one copy only.
docker run --rm -v nexusos-iso:/build nexusos-iso-builder rm -f "/build/$name"
echo "ISO: $out/$name"
