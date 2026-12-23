#!/usr/bin/env bash
# Test the shell of the built ISO: unpacks its root filesystem in a container
# and drives zsh through a real terminal.   tools/iso/test-zsh.sh [ISO]
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
iso="${1:-}"
[[ -n "$iso" ]] || iso="$(ls -t "${NEXUS_ISO_DIR:-$here/../../../build/iso}"/nexusos-*.iso | head -1)"
# SYS_ADMIN: to give the unpacked system the container's own /dev and /proc.
docker run --rm --init --memory 3g --cap-add SYS_ADMIN \
  --security-opt apparmor=unconfined --security-opt seccomp=unconfined \
  -v "$iso":/nexusos.iso:ro -v "$here":/tools:ro nexusos-iso-builder bash -c '
    set -e
    cd /tmp
    xorriso -osirrox on -indev /nexusos.iso -extract /live/filesystem.squashfs fs >/dev/null 2>&1
    unsquashfs -q -n -processors 4 -d r fs >/dev/null
    rm fs
    mount --rbind /dev r/dev
    mount -t proc proc r/proc
    mount -t tmpfs tmpfs r/tmp
    cp /tools/zsh_test.py r/tmp/
    chroot r /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin python3 -I -B /tmp/zsh_test.py'
