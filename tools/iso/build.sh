#!/usr/bin/env bash
# Build nexusos-<version>-amd64.iso (BIOS and UEFI, Secure Boot capable).
#   tools/iso/build.sh [--bins DIR [--deb FILE]] [--out DIR]
# --bins DIR  install every DIR/nexus-* program into /usr/bin
# --deb FILE  the finished package of these programs (tools/deb/build.sh), so that
#             the ISO holds the very file that is released. Without it, one is made.
# --out DIR   where the finished ISO goes. Default: $NEXUS_ISO_DIR, or else
#             ../build/iso next to the repository.
# The root filesystem and squashfs are made in the Docker volume "nexusos-iso",
# which keeps Linux ownership and permissions. No root and no --privileged.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
bins="" deb="" out="${NEXUS_ISO_DIR:-$root/../build/iso}"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --bins) bins="$(cd "$2" && pwd)"; shift 2 ;;
    --deb) deb="$(realpath -e "$2")"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    *) echo "usage: $0 [--bins DIR [--deb FILE]] [--out DIR]" >&2; exit 2 ;;
  esac
done
# NEXUS_VERSION: a test version, as for tools/deb/build.sh.
version="${NEXUS_VERSION:-$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' "$root/Cargo.toml")}"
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
  -v "$root/tools/iso":/src/tools/iso:ro
  -v "$root/tools/deb":/src/tools/deb:ro
  -v "$root/docs/releases":/src/docs/releases:ro
  -v nexusos-iso:/build
  -e VERSION="$version")
# Menu entries, icons and services of all our programs; not the source.
for data in "$root"/{apps,crates}/nexus-*/data; do
  [[ -d "$data" ]] && args+=(-v "$data:/src${data#"$root"}:ro")
done
[[ -n "$bins" ]] && args+=(-v "$bins":/bins:ro)
[[ -n "$deb" ]] && args+=(-v "$deb":/nexusos.deb:ro)
docker run "${args[@]}" nexusos-iso-builder bash /src/tools/iso/build-inside.sh
name="nexusos-$version-amd64.iso"
# Stream it out: works with rootless and rootful Docker, and you own the file.
docker run --rm -v nexusos-iso:/build:ro nexusos-iso-builder cat "/build/$name" >"$out/$name.part"
mv "$out/$name.part" "$out/$name"
# Keep one copy only.
docker run --rm -v nexusos-iso:/build nexusos-iso-builder rm -f "/build/$name"
echo "ISO: $out/$name"
