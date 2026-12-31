#!/usr/bin/env bash
# Going back to a restore point in a virtual machine (see restore_mini_test.py): a
# small system from a mirror, our restore programs in a package "nexusos" 0.1.1
# and 0.1.2, BIOS GRUB, one ext4 partition. Slow without KVM.
#   tools/iso/restore-mini.sh BINS OUT [ext4|luks|boot]
# "boot" gives /boot a partition of its own, as an encrypted install has.
# BINS holds nexus-appd and nexus-restore. Needs root (a container or VM of its
# own): it writes only into OUT and the loop device it makes on OUT/disk.img.
# SUITE, MIRROR and KERNEL choose the system; the default is Debian 13.
set -euo pipefail
bins="$(realpath "${1:?where the programs are}")"
out="$(realpath -m "${2:?where to}")"
root="$(cd "$(dirname "$0")/../.." && pwd)"
suite="${SUITE:-trixie}" mirror="${MIRROR:-http://deb.debian.org/debian}"
kernel="${KERNEL:-linux-image-amd64}"
[[ $(id -u) == 0 ]] || { echo "restore-mini: only for root" >&2; exit 2; }
mkdir -p "$out"
rm -f "${out:?}/disk.img" "${out:?}/serial.log"

# Our package, twice.
package() { # version
  local d
  d="$(mktemp -d "${out:?}/pkg.XXXXXX")"
  local o="$root/distro/overlay"
  install -D -m 755 "$bins/nexus-appd" "$d/usr/libexec/nexus-appd"
  install -D -m 755 "$bins/nexus-restore" "$d/usr/libexec/nexus-restore"
  for f in usr/share/initramfs-tools/hooks/nexus-restore usr/share/initramfs-tools/scripts/local-bottom/nexus-restore \
    etc/grub.d/12_nexus_restore etc/grub.d/99_zz_nexus_restore; do
    install -D -m 755 "$o/$f" "$d/$f"
  done
  install -D -m 644 "$root/tools/deb/units/nexus-restore-first.service" "$d/usr/lib/systemd/system/nexus-restore-first.service"
  mkdir -p "$d/usr/lib/systemd/system/multi-user.target.wants" "$d/DEBIAN" "$d/usr/bin"
  ln -s ../nexus-restore-first.service "$d/usr/lib/systemd/system/multi-user.target.wants/"
  echo "program $1" >"$d/usr/bin/nx-prog"
  echo "helper $1" >"$d/usr/bin/nx-suid"
  chmod 4755 "$d/usr/bin/nx-suid"
  echo "setting $1" >"$d/etc/nx.conf"
  printf 'Package: nexusos\nVersion: %s\nArchitecture: amd64\nMaintainer: t <t@invalid>\nDescription: test\n' "$1" >"$d/DEBIAN/control"
  printf '#!/bin/sh\nset -e\nupdate-initramfs -u\nupdate-grub\n' >"$d/DEBIAN/postinst"
  chmod 755 "$d/DEBIAN/postinst" "$d"
  dpkg-deb --root-owner-group -Zgzip --build "$d" "$out/nexusos_$1.deb" >/dev/null
  find "${d:?}" -delete
}
package 0.1.1
package 0.1.2

truncate -s 4G "$out/disk.img"
total=$((4 * 1024 * 1024 * 1024))
start=2048 bootsize=0
[[ ${3:-ext4} != boot ]] || bootsize=$((768 * 2048))
if ((bootsize)); then
  printf 'start=%s, size=%s, type=83\nstart=%s, type=83, bootable\n' $start $bootsize $((start + bootsize)) | sfdisk -q "$out/disk.img"
else
  echo "start=$start, type=83, bootable" | sfdisk -q "$out/disk.img"
fi
mnt="$(mktemp -d "${out:?}/mnt.XXXXXX")"
dev="" part="" bootpart="" mapped=""
clean() {
  mountpoint -q "${mnt:?}" && umount -R "${mnt:?}"
  [[ -z $mapped ]] || cryptsetup close "$mapped"
  [[ -z $part ]] || losetup -d "$part"
  [[ -z $bootpart ]] || losetup -d "$bootpart"
  [[ -z $dev ]] || losetup -d "$dev"
  rmdir "${mnt:?}" 2>/dev/null || true
}
trap clean EXIT
# Two loop devices, the whole image and its partition: no partition nodes needed.
dev="$(losetup --show -f "$out/disk.img")"
offset=$(((start + bootsize) * 512))
part="$(losetup --show -f -o $offset --sizelimit $((total - offset)) "$out/disk.img")"
[[ $(losetup -n -O BACK-FILE "$dev") == "$out/disk.img" ]]
mkfs.ext4 -q -F -L nxroot "$part"
mount "$part" "$mnt"
packages="systemd-sysv,initramfs-tools,$kernel,grub-pc-bin,grub2-common,e2fsprogs,kmod,passwd,login,util-linux,zstd,dpkg-repack,udev"
[[ ${3:-ext4} != luks ]] || packages="$packages,cryptsetup,cryptsetup-initramfs"
# Straight onto the disk; mmdebstrap wants an empty folder.
rmdir "${mnt:?}/lost+found"
mmdebstrap --variant=apt --include="$packages" ${COMPONENTS:+--components="$COMPONENTS"} \
  "$suite" "$mnt" "$mirror" >"$out/mmdebstrap.log" 2>&1 ||
  { tail -20 "$out/mmdebstrap.log" >&2; exit 1; }

# /boot onto its own partition, once the system is there.
if ((bootsize)); then
  bootpart="$(losetup --show -f -o $((start * 512)) --sizelimit $((bootsize * 512)) "$out/disk.img")"
  mkfs.ext4 -q -F -L nxboot "$bootpart"
  mv "$mnt/boot" "$mnt/boot.made"
  mkdir "$mnt/boot"
  mount "$bootpart" "$mnt/boot"
  rmdir "$mnt/boot/lost+found"
  cp -a "$mnt/boot.made/." "$mnt/boot/"
  rm -rf "${mnt:?}/boot.made"
fi

sed -i 's/^ID=.*/ID=nexusos/' "$mnt/usr/lib/os-release"
echo 'LABEL=nxroot / ext4 errors=remount-ro 0 1' >"$mnt/etc/fstab"
((!bootsize)) || echo 'LABEL=nxboot /boot ext4 defaults 0 2' >>"$mnt/etc/fstab"
echo nexus-test >"$mnt/etc/hostname"
mkdir -p "$mnt/root/debs" "$mnt/etc/default" "$mnt/etc/systemd/system/serial-getty@ttyS0.service.d"
cp "$out"/nexusos_*.deb "$mnt/root/debs/"
cat >"$mnt/etc/default/grub" <<'GRUB'
GRUB_DEFAULT=0
GRUB_TIMEOUT=3
GRUB_TIMEOUT_STYLE=menu
GRUB_CMDLINE_LINUX="console=ttyS0 panic=3 net.ifnames=0"
GRUB_CMDLINE_LINUX_DEFAULT="quiet splash"
GRUB_TERMINAL=serial
GRUB_SERIAL_COMMAND="serial --unit=0 --speed=115200"
GRUB_DISABLE_OS_PROBER=true
GRUB_RECORDFAIL_TIMEOUT=3
GRUB
cat >"$mnt/etc/systemd/system/serial-getty@ttyS0.service.d/nx.conf" <<'UNIT'
[Service]
ExecStart=
ExecStart=-/sbin/agetty --autologin root -L 115200 ttyS0 dumb
UNIT
echo 'echo NX-LOGIN $(cat /proc/uptime)' >>"$mnt/root/.profile"

release="$(basename "$mnt"/boot/vmlinuz-*)"
release="${release#vmlinuz-}"
dir=/boot
((!bootsize)) || dir=
grub-install --target=i386-pc --boot-directory="$mnt/boot" --modules="part_msdos ext2" "$dev" >"$out/grub.log" 2>&1
# The first start only: the machine writes its own menu with update-grub.
cat >"$mnt/boot/grub/grub.cfg" <<CFG
serial --unit=0 --speed=115200
terminal_input serial
terminal_output serial
set timeout=1
menuentry first {
  linux $dir/vmlinuz-$release root=LABEL=nxroot ro console=ttyS0 panic=3
  initrd $dir/initrd.img-$release
}
CFG
sync
umount -R "$mnt"
losetup -d "$part"; part=""
[[ -z $bootpart ]] || { losetup -d "$bootpart"; bootpart=""; }
losetup -d "$dev"; dev=""

python3 -I "$root/tools/iso/restore_mini_test.py" "$out/disk.img" "$out/serial.log"
