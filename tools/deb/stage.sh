#!/usr/bin/env bash
# Put every file of NexusOS where it belongs, under ROOT:
#   tools/deb/stage.sh SRC BINS ROOT
# The one list of what the `nexusos` package holds; the ISO installs that package.
# Files of other packages that we change are not here: see postinst.
set -euo pipefail
src="$1" bins="$2" root="$3"

put() { install -D -m "${3:-644}" "$1" "$root/$2"; }

cp -r --no-preserve=ownership "$src/distro/overlay/." "$root/"
grep -v '^#' "$src/tools/deb/image-only" | while read -r file; do rm -f "${root:?}/$file"; done
# greetd's own file: postinst puts ours there.
rm -f "${root:?}/etc/greetd/config.toml"

# Programs. The installer and its window are for the live image only.
for f in "$bins"/nexus-*; do
  case ${f##*/} in
    nexus-installer | nexus-setup) ;;
    nexus-system-helper | nexus-castd | nexus-appd | nexus-restore | nexus-remoted | nexus-faced) put "$f" "usr/libexec/${f##*/}" 755 ;;
    nexus-admin-helper) put "$f" usr/libexec/nexusos/nexus-admin-helper 755 ;;
    *) put "$f" "usr/bin/${f##*/}" 755 ;;
  esac
done
put "$bins/libpam_nexus_pin.so" usr/lib/x86_64-linux-gnu/security/pam_nexus_pin.so
# The same module once more for the `keyring` line, under a name that older
# packages lack: after a downgrade that line is then skipped.
put "$bins/libpam_nexus_pin.so" usr/lib/x86_64-linux-gnu/security/pam_nexus_keyring.so
put "$bins/libpam_nexus_face.so" usr/lib/x86_64-linux-gnu/security/pam_nexus_face.so
# Face unlock's models and their licences, when the build has them
# (tools/models/face.sh). Without them there is no folder and no face unlock.
if [ -d "$bins/face" ]; then
  for f in "$bins"/face/*; do put "$f" "usr/share/nexus/face/${f##*/}"; done
fi

# Our Firefox add-on, when the build was given it signed (tools/addon/firefox.sh).
# Without it there is no host, no manifest and no policy. postinst puts the
# policy that installs it into Firefox's folder in /etc.
if [ -d "$bins/firefox" ]; then
  data="$src/apps/nexus-get/data"
  put "$bins/firefox/nexus-get@nexusos.org.xpi" usr/share/nexus/firefox/nexus-get@nexusos.org.xpi
  put "$data/nexus-get-firefox" usr/libexec/nexus-get-firefox 755
  put "$data/org.nexusos.get.json" usr/lib/mozilla/native-messaging-hosts/org.nexusos.get.json
  put "$data/firefox-policies.json" usr/share/nexusos/defaults/policies.json
fi

# Menu entries and icons.
for data in "$src"/apps/*/data; do
  app="$(basename "$(dirname "$data")")"
  [ "$app" = nexus-setup ] && continue
  for f in "$data"/org.nexusos.*.desktop; do
    [ -f "$f" ] && put "$f" "usr/share/applications/${f##*/}"
  done
  for f in "$data"/org.nexusos.*.svg; do
    [ -f "$f" ] && put "$f" "usr/share/icons/hicolor/scalable/apps/${f##*/}"
  done
done

data="$src/apps/nexus-files/data"
put "$data/org.freedesktop.FileManager1.service" usr/share/dbus-1/services/org.freedesktop.FileManager1.service
put "$data/mimeapps.list" etc/xdg/mimeapps.list
put "$src/apps/nexus-apps/data/nexusos-apps-repair.desktop" etc/xdg/autostart/nexusos-apps-repair.desktop
for name in weather:nexus-forecast remind:nexus-agenda disks:nexus-disks; do
  for unit in service timer; do
    put "$src/crates/${name#*:}/data/nexus-${name%:*}.$unit" "usr/lib/systemd/user/nexus-${name%:*}.$unit"
  done
done
for unit in service timer path; do
  put "$src/crates/nexus-backup/data/nexus-backup.$unit" "usr/lib/systemd/user/nexus-backup.$unit"
done
put "$src/crates/nexus-admin/data/org.nexusos.admin.policy" usr/share/polkit-1/actions/org.nexusos.admin.policy
put "$src/crates/nexus-faced/data/org.nexusos.face.policy" usr/share/polkit-1/actions/org.nexusos.face.policy
data="$src/crates/nexus-portal/data"
put "$data/nexus.portal" usr/share/xdg-desktop-portal/portals/nexus.portal
put "$data/nexusos-portals.conf" usr/share/xdg-desktop-portal/nexusos-portals.conf
put "$data/org.freedesktop.impl.portal.desktop.nexus.service" \
  usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.nexus.service
put "$data/nexus-portal.service" usr/lib/systemd/user/nexus-portal.service

mkdir -p "$root/usr/share/sounds" "$root/usr/share/fonts/truetype/nexusos"
cp -r --no-preserve=ownership "$src/assets/sounds/nexusos" "$root/usr/share/sounds/"
cp "$src"/assets/fonts/*/*.ttf "$root/usr/share/fonts/truetype/nexusos/"
put "$src/assets/logo/app-icon.svg" usr/share/icons/hicolor/scalable/apps/nexusos.svg
put "$src/assets/logo/mark-one-colour.svg" usr/share/icons/hicolor/symbolic/apps/nexusos-symbolic.svg
put "$src/config/security/50unattended-upgrades-nexus" etc/apt/apt.conf.d/50unattended-upgrades-nexus

# What postinst puts into other packages' files.
put "$src/config/security/nftables.conf" usr/share/nexusos/defaults/nftables.conf
put "$src/distro/overlay/etc/greetd/config.toml" usr/share/nexusos/defaults/greetd.toml
put "$src/distro/os-release" usr/share/nexusos/defaults/os-release

# Updates: the key the source in the overlay is signed with, "What's new" of
# every version, newest first, and the units.
put "$src/distro/keys/nexusos-archive-keyring.gpg" usr/share/keyrings/nexusos-archive-keyring.gpg
mkdir -p "$root/usr/share/nexusos"
find "$src/docs/releases" -name '[0-9]*.md' ! -name '*-checklist.md' | sort -rV | xargs cat >"$root/usr/share/nexusos/news.md"
units="$src/tools/deb/units"
for unit in tonight.service tonight.timer repair.service; do
  put "$units/nexus-update-$unit" "usr/lib/systemd/system/nexus-update-$unit"
done
for unit in notify.service notify.timer; do
  put "$units/nexus-update-$unit" "usr/lib/systemd/user/nexus-update-$unit"
done
mkdir -p "$root/usr/lib/systemd/system/multi-user.target.wants"
ln -sfn ../nexus-update-repair.service "$root/usr/lib/systemd/system/multi-user.target.wants/nexus-update-repair.service"
put "$units/nexus-restore-first.service" usr/lib/systemd/system/nexus-restore-first.service
ln -sfn ../nexus-restore-first.service "$root/usr/lib/systemd/system/multi-user.target.wants/nexus-restore-first.service"

# The same permissions however the checkout has them.
find "$root" -type d -exec chmod 755 {} +
find "$root" -type f -perm /100 -exec chmod 755 {} +
find "$root" -type f ! -perm /100 -exec chmod 644 {} +
chmod 755 "$root"/usr/libexec/nexus/* "$root"/etc/grub.d/*
