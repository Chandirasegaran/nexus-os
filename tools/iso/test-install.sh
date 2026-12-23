#!/usr/bin/env bash
# Installer tests in QEMU (KVM, headless). Disks are image files only.
#   tools/iso/test-install.sh [-j 2] SCENARIO...|all
# Scenarios: uefi bios encrypted secureboot alongside freespace manual refusals powercut
# NEXUS_ISO       the ISO to test (default: newest in ../build/iso*)
# NEXUS_TEST_BIN  use this nexus-installer instead of the one in the ISO
# NEXUS_VM_DIR    where images, screens and logs go (default ../build/vm)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
jobs=1
[[ ${1:-} == -j ]] && { jobs=$2; shift 2; }
(( jobs <= 2 )) || { echo "at most 2 at a time (2 GB each)" >&2; exit 2; }
[[ $# -gt 0 ]] || { sed -n '2,8p' "$0"; exit 2; }
[[ $1 == all ]] && set -- uefi bios encrypted secureboot alongside freespace manual refusals powercut
logs="${NEXUS_VM_DIR:-$here/../../../build/vm}/install"
mkdir -p "$logs"
printf '%s\n' "$@" | xargs -P "$jobs" -I{} sh -c \
  'PYTHONDONTWRITEBYTECODE=1 python3 "$1/install_test.py" "$2" 2>&1 | tee "$3/$2.log"; grep -q "^PASS " "$3/$2.log"' \
  _ "$here" {} "$logs"
