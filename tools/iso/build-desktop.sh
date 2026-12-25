#!/usr/bin/env bash
# build.sh with a work volume of its own, so two builds can run side by side.
#   tools/iso/build-desktop.sh --bins DIR [--deb FILE] --out DIR2
# NEXUS_ISO_VOLUME names the volume (default nexusos-iso-desktop).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
volume="${NEXUS_ISO_VOLUME:-nexusos-iso-desktop}"
copy="$here/.build-$$.sh"
trap 'rm -f "$copy"' EXIT
# Only the volume mounts change; the builder image keeps its name.
sed "s/nexusos-iso:\/build/$volume:\/build/g" "$here/build.sh" >"$copy"
bash "$copy" "$@"
