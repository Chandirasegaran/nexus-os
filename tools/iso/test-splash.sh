#!/usr/bin/env bash
# Tests of the boot and shutdown screen in QEMU (KVM, headless).
#   tools/iso/test-splash.sh [-j 2] SCENARIO...|all
# Scenarios: chain main colours hz120 password service repeat times
# NEXUS_INSTALLED  install_test.py's folder of kept disks, for chain
# NEXUS_ISO     the ISO to test (default: newest in ../build/iso-splash)
# NEXUS_VM_DIR  where screens and logs go (default ../build/vm/splash)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
jobs=1
[[ ${1:-} == -j ]] && { jobs=$2; shift 2; }
(( jobs <= 2 )) || { echo "at most 2 at a time (2 GB each)" >&2; exit 2; }
[[ $# -gt 0 ]] || { sed -n '2,9p' "$0"; exit 2; }
[[ $1 == all ]] && set -- chain main colours hz120 password service repeat times
iso="${NEXUS_ISO:-$(ls -t "$here"/../../../build/iso-splash/nexusos-*.iso | head -1)}"
out="${NEXUS_VM_DIR:-$here/../../../build/vm/splash}"
mkdir -p "$out/files"
out="$(cd "$out" && pwd)"
# Kernel, initramfs, colour file and program, taken out of the ISO.
if [[ ! "$out/files/done" -nt "$iso" ]]; then
  rm -rf "$out/files"; mkdir -p "$out/files"
  docker run --rm -v "$(dirname "$(realpath "$iso")")":/iso:ro -v "$out/files":/out nexusos-iso-builder sh -c "
    set -e; cd /tmp
    xorriso -osirrox on -indev '/iso/$(basename "$iso")' -extract /live/vmlinuz /out/vmlinuz \
      -extract /live/initrd.img /out/initrd.img -extract /live/nexus-splash.img /out/nexus-splash.img \
      -extract /live/filesystem.squashfs /tmp/fs.sq 2>/dev/null
    unsquashfs -q -d r fs.sq usr/bin/nexus-splash >/dev/null
    cp r/usr/bin/nexus-splash /out/; chmod 755 /out/nexus-splash; chmod 644 /out/*.img /out/vmlinuz
    "
  # Newer than the ISO: the archive keeps the build's times.
  : >"$out/files/done"
fi
f="$out/files"
printf '%s\n' "$@" | xargs -P "$jobs" -I{} sh -c \
  'PYTHONDONTWRITEBYTECODE=1 python3 "$1/splash_test.py" "$2" "$3" "$4" "$5/vmlinuz" "$5/initrd.img" \
     "$5/nexus-splash.img" "$5/nexus-splash" 2>&1 | tee "$4/$2.log"; grep -q "^PASS " "$4/$2.log"' \
  _ "$here" {} "$iso" "$out" "$f"
