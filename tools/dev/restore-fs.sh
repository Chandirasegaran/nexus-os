#!/usr/bin/env bash
# The restore point engine on ext4, xfs and btrfs, each a small file system in
# a file: make, "update", go back and forward, a power cut after every step,
# refusals. Needs root and loop mounts; nothing of this computer is touched
# beyond one new folder in /var/tmp.
#   tools/dev/restore-fs.sh
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
[[ $(id -u) == 0 ]] || { echo "restore-fs: only for root (in a container or VM)" >&2; exit 2; }
work="$(mktemp -d /var/tmp/nexus-restore.XXXXXX)"
clean() {
  for fs in ext4 xfs btrfs; do
    umount "${work:?}/m-$fs" 2>/dev/null || true
    rmdir "${work:?}/m-$fs" 2>/dev/null || true
    rm -f "${work:?}/$fs.img"
  done
  rmdir "${work:?}" || true
}
trap clean EXIT
failed=0
for fs in ext4 xfs btrfs; do
  command -v "mkfs.$fs" >/dev/null || { echo "SKIP $fs: no mkfs.$fs"; continue; }
  # 1 GB in all, and only what is written takes room.
  truncate -s 340M "${work:?}/$fs.img"
  case $fs in
    ext4) mkfs.ext4 -q -F "${work:?}/$fs.img" ;;
    *) "mkfs.$fs" -q -f "${work:?}/$fs.img" ;;
  esac
  mkdir -p "${work:?}/m-$fs"
  mount -o loop "${work:?}/$fs.img" "${work:?}/m-$fs"
  if NEXUS_RESTORE_DIR="${work:?}/m-$fs" cargo test -q -j2 --locked --manifest-path "$root/Cargo.toml" \
    -p nexus-restore --test fs -- --ignored --test-threads=1 --nocapture; then
    echo "PASS $fs"
  else
    echo "FAIL $fs"; failed=1
  fi
  umount "${work:?}/m-$fs"
done
exit $failed
