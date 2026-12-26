#!/usr/bin/env bash
# mmdebstrap customize hook. $1 is the new root filesystem.
set -euo pipefail
root="$1"; src=/src

# The machine's own settings and the live image's parts, which no package owns.
grep -v '^#' "$src/tools/deb/image-only" | while read -r file; do
  install -D -m 644 "$src/distro/overlay/$file" "$root/$file"
done
chmod 755 "$root"/usr/libexec/nexus/live-setup "$root"/usr/libexec/nexus/boot-report \
  "$root"/usr/libexec/nexus/live-welcome

# Everything of ours: the same package an installed system is updated with.
if [ -n "${NEXUS_DEB:-}" ]; then
  cp "$NEXUS_DEB" "$root/tmp/nexusos.deb"
  chroot "$root" dpkg --force-confold --install /tmp/nexusos.deb
  rm "$root/tmp/nexusos.deb"
  # The installer and its window: for the live image only.
  for f in nexus-installer nexus-setup; do
    install -m 755 "/bins/$f" "$root/usr/bin/$f"
  done
  # Keeps the writes of ntfsresize in order. Without it Windows is not made smaller.
  install -D -m 644 /bins/libnexus_write_order.so "$root/usr/lib/nexusos/libnexus_write_order.so"
  data="$src/apps/nexus-setup/data"
  install -D -m 644 "$data/org.nexusos.Setup.desktop" "$root/usr/share/applications/org.nexusos.Setup.desktop"
  install -D -m 644 "$data/org.nexusos.Setup.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Setup.svg"
  for f in "$root"/usr/bin/nexus-* "$root"/usr/libexec/nexus-* "$root"/usr/libexec/nexusos/nexus-*; do
    missing="$(chroot "$root" ldd "${f#"$root"}" 2>&1 | grep 'not found' || true)"
    [ -z "$missing" ] || { echo "ERROR: ${f##*/} needs libraries that are not installed:"; echo "$missing"; exit 1; }
  done
fi

# The light of the microphone key needs a driver of ours, and the image must have
# it. The key DKMS signed it with would be the same on every computer: gone.
if [ -n "${NEXUS_DEB:-}" ]; then
  ls "$root"/lib/modules/*/updates/dkms/lenovo-wmi-hotkey-utilities.ko* ||
    grep -qs '^CONFIG_LENOVO_WMI_HOTKEY_UTILITIES=' "$root"/boot/config-* ||
    { echo "ERROR: the light driver was not built"; exit 1; }
  rm -f "$root"/var/lib/dkms/mok.*
fi

chroot "$root" locale-gen
# Database for the "which package has this command" answer.
# Without our own list: an image is made before the release that fills it.
ours="$root/etc/apt/sources.list.d/nexusos.sources"
[ ! -f "$ours" ] || mv "$ours" "$root/nexusos.sources"
chroot "$root" apt-get update -q
[ ! -f "$root/nexusos.sources" ] || mv "$root/nexusos.sources" "$ours"
chroot "$root" update-command-not-found
if chroot "$root" dpkg-query -W -f='${db:Status-Status}' cups-browsed 2>/dev/null | grep -qx installed; then
  echo "ERROR: cups-browsed is in the image"; exit 1
fi
chroot "$root" systemctl enable nexus-live-setup.service nexus-boot-report.service
chroot "$root" update-initramfs -u -k all

# Each machine makes its own identity on first start.
: >"$root/etc/machine-id"
rm -f "$root/var/lib/dbus/machine-id"

# No account may ship with a password or password-free admin rights.
if awk -F: '$2 !~ /^[!*]/ {print $1; bad=1} END{exit !bad}' "$root/etc/shadow"; then
  echo "ERROR: the accounts above have a password or an empty one"; exit 1
fi
if grep -rsn NOPASSWD "$root/etc/sudoers" "$root/etc/sudoers.d"; then
  echo "ERROR: password-free sudo rule in the image"; exit 1
fi
