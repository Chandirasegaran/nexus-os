#!/usr/bin/env bash
# Runs inside the builder container. See build.sh.
set -euo pipefail
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(date +%s)}"
src=/src build=/build
work="$build/work"; rootfs="$work/rootfs"; iso="$work/iso"
rm -rf "$work"; mkdir -p "$rootfs" "$iso/live" "$iso/boot/grub" "$build/apt-cache"

packages="$(sed 's/#.*//' "$src/distro/packages.list" | tr -s ' \t' '\n' | grep . | paste -sd,)"
mirror=http://deb.debian.org/debian
comp="main non-free-firmware"

# Mozilla's signing key, 35BA A0B3 3E9E B396 F59C A838 C0BA 5CE6 DC63 15A3.
# apt reads it here while building and at the same path in the image later.
mozilla=/etc/apt/keyrings/packages.mozilla.org.asc
install -D -m 644 "$src/distro/overlay$mozilla" "$mozilla"

mmdebstrap --mode=root --variant=minbase --format=directory \
  --aptopt='APT::Install-Recommends "false"' \
  --include="$packages" \
  --setup-hook='mkdir -p "$1/var/cache/apt/archives" "$1/etc/apt/preferences.d" "$1/etc/apt/keyrings"' \
  --setup-hook="copy-in $src/distro/overlay/etc/apt/preferences.d/nexus-kernel /etc/apt/preferences.d" \
  --setup-hook="copy-in $src/distro/overlay/etc/apt/preferences.d/nexus-mozilla /etc/apt/preferences.d" \
  --setup-hook="copy-in $src/distro/overlay$mozilla /etc/apt/keyrings" \
  --setup-hook="sync-in $build/apt-cache /var/cache/apt/archives" \
  --customize-hook="sync-out /var/cache/apt/archives $build/apt-cache" \
  --customize-hook="$src/distro/hooks/customize.sh \"\$1\"" \
  trixie "$rootfs" \
  "deb $mirror trixie $comp" \
  "deb $mirror trixie-updates $comp" \
  "deb $mirror trixie-backports $comp" \
  "deb http://security.debian.org/debian-security trixie-security $comp" \
  "deb [arch=amd64 signed-by=$mozilla] https://packages.mozilla.org/apt mozilla main"

# Report sizes before the package database is out of reach.
chroot "$rootfs" dpkg-query -W -f='${Installed-Size} ${Package}\n' | sort -rn >"$build/package-sizes.txt"

kernel="$(ls "$rootfs"/boot/vmlinuz-* | sort -V | tail -1)"
cp "$kernel" "$iso/live/vmlinuz"
cp "$rootfs/boot/initrd.img-${kernel##*/vmlinuz-}" "$iso/live/initrd.img"
mksquashfs "$rootfs" "$iso/live/filesystem.squashfs" -noappend -no-progress \
  -comp zstd -Xcompression-level 19 -b 1M -mem 1G -processors 8 \
  -wildcards -e 'boot/initrd.img-*' 'proc/*' 'sys/*' 'dev/*' 'run/*' 'tmp/*'

# vt.default_*: the text console gets the splash's colour, so switching the screen
# from the splash to the desktop never flashes black.
cat >"$iso/boot/grub/grub.cfg" <<CFG
set default=0
set timeout=3
search --no-floppy --set=root --file /live/filesystem.squashfs
insmod all_video
set gfxpayload=keep
menuentry "Start NexusOS $VERSION (live)" {
  linux /live/vmlinuz boot=live quiet splash loglevel=3 vt.global_cursor_default=0 vt.default_red=21 vt.default_grn=58 vt.default_blu=48
  initrd /live/initrd.img
}
menuentry "Start NexusOS (safe graphics)" {
  linux /live/vmlinuz boot=live nomodeset
  initrd /live/initrd.img
}
CFG

# UEFI: Debian's signed shim and GRUB, so Secure Boot can stay on.
esp="$work/efiboot.img"
cat >"$work/esp.cfg" <<'CFG'
search --no-floppy --set=root --file /live/filesystem.squashfs
# prefix stays where GRUB's own modules are (inside the image).
configfile ($root)/boot/grub/grub.cfg
CFG
mkfs.vfat -C -n NEXUSEFI "$esp" 8192 >/dev/null
mmd -i "$esp" ::/EFI ::/EFI/BOOT ::/EFI/debian ::/boot ::/boot/grub
mcopy -i "$esp" /usr/lib/shim/shimx64.efi.signed ::/EFI/BOOT/BOOTX64.EFI
mcopy -i "$esp" /usr/lib/grub/x86_64-efi-signed/gcdx64.efi.signed ::/EFI/BOOT/grubx64.efi
[ -e /usr/lib/shim/mmx64.efi.signed ] && mcopy -i "$esp" /usr/lib/shim/mmx64.efi.signed ::/EFI/BOOT/mmx64.efi
mcopy -i "$esp" "$work/esp.cfg" ::/EFI/debian/grub.cfg
# From a USB stick the CD build of GRUB (gcdx64) reads /boot/grub on the ESP
# partition it was started from; without this it stops at a "grub>" prompt.
mcopy -i "$esp" "$work/esp.cfg" ::/boot/grub/grub.cfg
mkdir -p "$iso/EFI"; mcopy -s -i "$esp" ::/EFI/BOOT ::/EFI/debian "$iso/EFI/"

# BIOS: GRUB El Torito image.
grub-mkstandalone -O i386-pc-eltorito -o "$iso/boot/grub/bios.img" \
  --install-modules="linux normal iso9660 biosdisk search search_fs_file configfile all_video gfxterm test echo" \
  --modules="linux normal iso9660 biosdisk search search_fs_file configfile all_video" --locales="" --fonts="" --themes="" \
  "boot/grub/grub.cfg=$work/esp.cfg"

out="$build/nexusos-$VERSION-amd64.iso"
rm -f "$out"
xorriso -as mkisofs -iso-level 3 -full-iso9660-filenames -volid NEXUSOS -J -joliet-long -R \
  --grub2-mbr /usr/lib/grub/i386-pc/boot_hybrid.img --protective-msdos-label \
  -b boot/grub/bios.img -no-emul-boot -boot-load-size 4 -boot-info-table --grub2-boot-info \
  --efi-boot --interval:appended_partition_2:all:: -no-emul-boot \
  -append_partition 2 0xef "$esp" -appended_part_as_gpt \
  -o "$out" "$iso"

echo "== ISO"; ls -l "$out" | awk '{printf "%s  %.0f MiB\n",$NF,$5/1048576}'
ls -l "$iso"/live | awk 'NR>1{printf "  %s %.0f MiB\n",$NF,$5/1048576}'
echo "== 20 biggest packages (installed size)"
head -20 "$build/package-sizes.txt" | awk '{printf "  %6.0f MiB  %s\n",$1/1024,$2}'
rm -rf "$work"
