#!/usr/bin/env bash
# Boot the ISO in QEMU (KVM, headless) and check that the live session is reached.
#   tools/iso/test-boot.sh uefi|bios|secureboot|all [ISO] [OUTPUT_DIR]
# "all" runs uefi and bios. Nothing outside OUTPUT_DIR is written.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
mode="${1:?usage: $0 uefi|bios|secureboot|all [ISO] [OUTPUT_DIR]}"
iso="${2:-}"
if [[ -z "$iso" ]]; then
  iso="$(ls -t "${NEXUS_ISO_DIR:-$here/../../../build/iso}"/nexusos-*.iso | head -1)"
fi
out="${3:-${NEXUS_VM_DIR:-$here/../../../build/vm}/boot-test}"
[[ $mode == all ]] && set -- uefi bios || set -- "$mode"
status=0
for m in "$@"; do
  python3 -I "$here/qemu_boot.py" "$m" "$iso" "$out/$m" || status=1
done
exit $status
