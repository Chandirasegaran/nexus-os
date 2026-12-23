#!/usr/bin/env bash
# Boot the ISO in QEMU (KVM, headless) and use the desktop: see desktop_test.py.
#   tools/iso/test-desktop.sh [2d|gl|all] [ISO] [OUTPUT_DIR] [--bins=DIR] [--boot]
# "gl" gives the guest virtio 3D through the host's render node (egl-headless);
# nothing touches the host's screens. --bins swaps programs into an older image
# for quick tries; the real check runs without it. --boot stops once booted.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
extra=()
args=()
for a in "$@"; do [[ $a == --bins=* || $a == --boot ]] && extra+=("$a") || args+=("$a"); done
set -- "${args[@]}"
mode="${1:-all}"
iso="${2:-}"
if [[ -z "$iso" ]]; then
  iso="$(ls -t "${NEXUS_ISO_DIR:-$here/../../../build/iso-desktop}"/nexusos-*.iso | head -1)"
fi
out="${3:-${NEXUS_VM_DIR:-$here/../../../build/vm}/desktop-test}"
status=0
[[ $mode == all || $mode == 2d ]] && { python3 -B "$here/desktop_test.py" "$iso" "$out/2d" "${extra[@]}" || status=1; }
if [[ $mode == all || $mode == gl ]]; then
  if [[ -e /dev/dri/renderD128 ]] && qemu-system-x86_64 -device help 2>&1 | grep -q virtio-vga-gl; then
    python3 -B "$here/desktop_test.py" "$iso" "$out/gl" --gl "${extra[@]}" || status=1
  else
    echo "skipped the 3D run: this host has no render node or no virtio-vga-gl"
  fi
fi
exit $status
