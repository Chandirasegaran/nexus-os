#!/usr/bin/env bash
# Make the package from staged files. Runs in a Debian container (or the ISO
# builder): tools/deb/make.sh SRC BINS VERSION OUT_DIR
set -euo pipefail
src="$1" bins="$2" version="$3" out="$4"
tree="$(mktemp -d)"
trap 'rm -rf "$tree"' EXIT
bash "$src/tools/deb/stage.sh" "$src" "$bins" "$tree"
install -m 644 "$src/tools/deb/md5-0.1.0" "$src/tools/deb/units-0.1.0" "$tree/usr/share/nexusos/"
mkdir -p "$tree/DEBIAN"
(cd "$tree" && find etc -type f | sed 's|^|/|' | sort) >"$tree/DEBIAN/conffiles"
# preinst gets "<md5>:<path>" for each.
conffiles="$(while read -r f; do printf '%s:%s ' "$(md5sum "$tree$f" | cut -d' ' -f1)" "$f"; done <"$tree/DEBIAN/conffiles")"
sed "s|@CONFFILES@|$conffiles|" "$src/tools/deb/preinst" >"$tree/DEBIAN/preinst"
sed "s/@PACKAGE_VERSION@/$version/g" "$src/tools/deb/postinst" >"$tree/DEBIAN/postinst"
install -m 755 "$src/tools/deb/postrm" "$tree/DEBIAN/postrm"
chmod 755 "$tree/DEBIAN/preinst" "$tree/DEBIAN/postinst"
(cd "$tree" && find . -path ./DEBIAN -prune -o -type f -printf '%P\0' | sort -z | xargs -0 md5sum) >"$tree/DEBIAN/md5sums"
# The package's changelog, from the same words as "What's new".
mkdir -p "$tree/usr/share/doc/nexusos"
awk -v date="$(LC_ALL=C date -R -u -d "@${SOURCE_DATE_EPOCH:-$(date +%s)}")" '
  function end() { if (seen) printf "\n -- NexusOS <noreply@nexusos.invalid>  %s\n\n", date }
  /^# NexusOS / { end(); seen = 1; printf "nexusos (%s) stable; urgency=medium\n\n", $3; next }
  !seen { next }
  /^## / { printf "  %s:\n", substr($0, 4); next }
  /^- / { printf "  * %s\n", substr($0, 3); next }
  NF { sub(/^ +/, ""); printf "    %s\n", $0 }
  END { end() }' "$tree/usr/share/nexusos/news.md" | gzip -n -9 >"$tree/usr/share/doc/nexusos/changelog.gz"
size="$(du -sk --exclude=DEBIAN "$tree" | cut -f1)"
cat >"$tree/DEBIAN/control" <<CONTROL
Package: nexusos
Version: $version
Architecture: amd64
Maintainer: NexusOS <noreply@nexusos.invalid>
Installed-Size: $size
Section: metapackages
Priority: optional
Protected: yes
Provides: nexus-desktop, nexus-apps, nexus-system
Replaces: nexus-desktop, nexus-apps, nexus-system
Conflicts: nexus-desktop, nexus-apps, nexus-system
Depends: libc6, libwayland-client0, libwayland-server0, libwayland-cursor0, libwayland-egl1,
 libxkbcommon0, xkb-data, libinput10, libseat1, libfontconfig1, libgbm1, libegl1,
 greetd, polkitd, dbus-user-session, nftables, network-manager, avahi-daemon,
 pipewire, pipewire-pulse, wireplumber, gstreamer1.0-plugins-base,
 gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-plugins-ugly,
 gstreamer1.0-pipewire, initramfs-tools, zsh, libglib2.0-bin, fontconfig,
 openssl, net-tools, curl, systemd-zram-generator, restic, gnome-keyring,
 libpam-gnome-keyring, libsecret-1-0
Description: NexusOS desktop, apps and system parts
 The window manager, shell, sign-in, apps and root helpers of NexusOS.
 One package, so that parts of two releases never mix.
CONTROL
mkdir -p "$out"
dpkg-deb --root-owner-group -Zxz --build "$tree" "$out/nexusos-$version.deb"
