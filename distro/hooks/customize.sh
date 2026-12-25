#!/usr/bin/env bash
# mmdebstrap customize hook. $1 is the new root filesystem.
set -euo pipefail
root="$1"; src=/src

cp -r --no-preserve=ownership "$src/distro/overlay/." "$root/"
chmod 755 "$root"/usr/libexec/nexus/*

# os-release belongs to base-files; divert it so upgrades do not overwrite ours.
chroot "$root" dpkg-divert --quiet --add --no-rename --divert /usr/lib/os-release.debian /usr/lib/os-release
sed "s/@VERSION@/$VERSION/g" "$src/distro/os-release" >"$root/usr/lib/os-release"
# The console login also shows our name.
chroot "$root" dpkg-divert --quiet --add --no-rename --divert /etc/issue.debian /etc/issue
printf 'NexusOS %s \\n \\l\n\n' "$VERSION" >"$root/etc/issue"

# The clock of the computer is in local time, as Windows keeps it. Said here
# too, so that a live session never writes UTC into it (systemd-timesyncd
# leaves a clock in local time alone).
printf '0.0 0 0.0\n0\nLOCAL\n' >"$root/etc/adjtime"

install -m 755 "$src/config/security/nftables.conf" "$root/etc/nftables.conf"
install -m 644 "$src/config/security/50unattended-upgrades-nexus" "$root/etc/apt/apt.conf.d/"

if compgen -G '/bins/nexus-*' >/dev/null; then
  for f in /bins/nexus-*; do
    [ -f "$f" ] && [ -x "$f" ] || continue
    install -m 755 "$f" "$root/usr/bin/"
    missing="$(chroot "$root" ldd "/usr/bin/${f##*/}" 2>&1 | grep 'not found' || true)"
    [ -z "$missing" ] || { echo "ERROR: ${f##*/} needs libraries that are not installed:"; echo "$missing"; exit 1; }
    echo "installed ${f##*/}"
  done
fi
# The root helper is started by D-Bus only and is no command for people.
if [ -f "$root/usr/bin/nexus-system-helper" ]; then
  mv "$root/usr/bin/nexus-system-helper" "$root/usr/libexec/nexus-system-helper"
  chroot "$root" systemctl enable nexus-privacy.service nexus-charge.service
fi
# Casting is started by D-Bus only, and is no command for people.
if [ -f "$root/usr/bin/nexus-castd" ]; then
  mv "$root/usr/bin/nexus-castd" "$root/usr/libexec/nexus-castd"
fi
# The PIN module of the sign-in screens.
if [ -f /bins/libpam_nexus_pin.so ]; then
  install -D -m 644 /bins/libpam_nexus_pin.so "$root/usr/lib/x86_64-linux-gnu/security/pam_nexus_pin.so"
  chroot "$root" systemctl enable nexus-authd.socket
  # The login screen takes a PIN too, once the password was used since start.
  # greetd's file includes the console's (`login`), which gets no PIN.
  pam="$root/etc/pam.d/greetd"
  [ "$(grep -c '^@include login$' "$pam")" = 1 ] || { echo "ERROR: unexpected $pam"; exit 1; }
  sed -i '/^@include login$/{
i auth    requisite    pam_nologin.so
i auth    [success=done default=ignore]    pam_nexus_pin.so
a auth    optional    pam_nexus_pin.so reset
}' "$pam"
fi
# A finger is asked for only beside the password field (nexus-lock-touch), not
# ahead of every password prompt of sudo, polkit and the console.
chroot "$root" pam-auth-update --disable fprintd
# Our terminal: its menu entry, icon, and the name other programs start it by.
if [ -x "$root/usr/bin/nexus-terminal" ]; then
  data="$src/apps/nexus-terminal/data"
  install -D -m 644 "$data/org.nexusos.Terminal.desktop" "$root/usr/share/applications/org.nexusos.Terminal.desktop"
  install -D -m 644 "$data/org.nexusos.Terminal.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Terminal.svg"
  chroot "$root" update-alternatives --install /usr/bin/x-terminal-emulator x-terminal-emulator /usr/bin/nexus-terminal 90
fi
# Our calculator: its menu entry and icon.
if [ -x "$root/usr/bin/nexus-calc" ]; then
  data="$src/apps/nexus-calc/data"
  install -D -m 644 "$data/org.nexusos.Calculator.desktop" "$root/usr/share/applications/org.nexusos.Calculator.desktop"
  install -D -m 644 "$data/org.nexusos.Calculator.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Calculator.svg"
fi
# The Snipping Tool and screen recorder.
if [ -x "$root/usr/bin/nexus-snip" ]; then
  data="$src/apps/nexus-snip/data"
  install -D -m 644 "$data/org.nexusos.Snip.desktop" "$root/usr/share/applications/org.nexusos.Snip.desktop"
  install -D -m 644 "$data/org.nexusos.Snip.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Snip.svg"
fi
# Our text editor and task manager: menu entry and icon; the helper that does
# the few things needing the administrator, and what polkit asks for each.
if [ -x "$root/usr/bin/nexus-edit" ]; then
  data="$src/apps/nexus-edit/data"
  install -D -m 644 "$data/org.nexusos.TextEditor.desktop" "$root/usr/share/applications/org.nexusos.TextEditor.desktop"
  install -D -m 644 "$data/org.nexusos.TextEditor.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.TextEditor.svg"
fi
# Our picture viewer: menu entry and icon.
if [ -x "$root/usr/bin/nexus-photos" ]; then
  data="$src/apps/nexus-photos/data"
  install -D -m 644 "$data/org.nexusos.Photos.desktop" "$root/usr/share/applications/org.nexusos.Photos.desktop"
  install -D -m 644 "$data/org.nexusos.Photos.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Photos.svg"
fi
# Weather: the app, and the one program that asks for it, every half hour.
if [ -x "$root/usr/bin/nexus-weather" ]; then
  data="$src/apps/nexus-weather/data"
  install -D -m 644 "$data/org.nexusos.Weather.desktop" "$root/usr/share/applications/org.nexusos.Weather.desktop"
  install -D -m 644 "$data/org.nexusos.Weather.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Weather.svg"
  data="$src/crates/nexus-forecast/data"
  install -D -m 644 "$data/nexus-weather.service" "$root/usr/lib/systemd/user/nexus-weather.service"
  install -D -m 644 "$data/nexus-weather.timer" "$root/usr/lib/systemd/user/nexus-weather.timer"
  chroot "$root" systemctl --global enable nexus-weather.timer
fi

# Our music player: menu entry and icon.
if [ -x "$root/usr/bin/nexus-music" ]; then
  data="$src/apps/nexus-music/data"
  install -D -m 644 "$data/org.nexusos.Music.desktop" "$root/usr/share/applications/org.nexusos.Music.desktop"
  install -D -m 644 "$data/org.nexusos.Music.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Music.svg"
fi
# Calendar and Clock, and the one program that rings for both.
for app in Calendar:nexus-calendar Clock:nexus-clock; do
  name=org.nexusos.${app%:*} program=${app#*:}
  [ -x "$root/usr/bin/$program" ] || continue
  data="$src/apps/$program/data"
  install -D -m 644 "$data/$name.desktop" "$root/usr/share/applications/$name.desktop"
  install -D -m 644 "$data/$name.svg" "$root/usr/share/icons/hicolor/scalable/apps/$name.svg"
done
if [ -x "$root/usr/bin/nexus-remind" ]; then
  data="$src/crates/nexus-agenda/data"
  install -D -m 644 "$data/nexus-remind.service" "$root/usr/lib/systemd/user/nexus-remind.service"
  install -D -m 644 "$data/nexus-remind.timer" "$root/usr/lib/systemd/user/nexus-remind.timer"
  chroot "$root" systemctl --global enable nexus-remind.timer
fi
if [ -x "$root/usr/bin/nexus-tasks" ]; then
  data="$src/apps/nexus-tasks/data"
  install -D -m 644 "$data/org.nexusos.TaskManager.desktop" "$root/usr/share/applications/org.nexusos.TaskManager.desktop"
  install -D -m 644 "$data/org.nexusos.TaskManager.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.TaskManager.svg"
fi
if [ -x "$root/usr/bin/nexus-admin-helper" ]; then
  install -D -m 755 "$root/usr/bin/nexus-admin-helper" "$root/usr/libexec/nexusos/nexus-admin-helper"
  rm -f "$root/usr/bin/nexus-admin-helper"
  install -D -m 644 "$src/crates/nexus-admin/data/org.nexusos.admin.policy" "$root/usr/share/polkit-1/actions/org.nexusos.admin.policy"
fi
# The app window, its root service and what starts it.
if [ -x "$root/usr/bin/nexus-appd" ]; then
  mv "$root/usr/bin/nexus-appd" "$root/usr/libexec/nexus-appd"
  data="$src/apps/nexus-apps/data"
  install -D -m 644 "$data/org.nexusos.Apps.desktop" "$root/usr/share/applications/org.nexusos.Apps.desktop"
  install -D -m 644 "$data/org.nexusos.Apps.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Apps.svg"
  chmod 755 "$root/etc/grub.d/11_nexus_undo"
  chroot "$root" systemctl enable nexus-appd-repair.service nexus-boot-good.service
  # Packages that hold the libraries of our own programs cannot be removed.
  mkdir -p "$root/usr/share/nexusos"
  chroot "$root" sh -c 'for f in /usr/bin/nexus-* /usr/libexec/nexus-*; do ldd "$f" 2>/dev/null; done |
    sed -n "s/.* => \(\/[^ ]*\) .*/\1/p" | sort -u | xargs -r readlink -f | sort -u |
    xargs -r dpkg -S 2>/dev/null | cut -d: -f1 | sort -u' >"$root/usr/share/nexusos/protected-packages"
fi
# Our Settings: its menu entry and icon.
if [ -x "$root/usr/bin/nexus-settings" ]; then
  data="$src/apps/nexus-settings/data"
  install -D -m 644 "$data/org.nexusos.Settings.desktop" "$root/usr/share/applications/org.nexusos.Settings.desktop"
  install -D -m 644 "$data/org.nexusos.Settings.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Settings.svg"
fi
# Our installer. It is taken off the installed system again (see nexus-installer).
if [ -x "$root/usr/bin/nexus-setup" ]; then
  data="$src/apps/nexus-setup/data"
  install -D -m 644 "$data/org.nexusos.Setup.desktop" "$root/usr/share/applications/org.nexusos.Setup.desktop"
  install -D -m 644 "$data/org.nexusos.Setup.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Setup.svg"
fi
# Our archive opener: menu entry and icon.
if [ -x "$root/usr/bin/nexus-archive" ]; then
  data="$src/apps/nexus-archive/data"
  install -D -m 644 "$data/org.nexusos.Archive.desktop" "$root/usr/share/applications/org.nexusos.Archive.desktop"
  install -D -m 644 "$data/org.nexusos.Archive.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Archive.svg"
fi
# Remote desktop: menu entry (it also opens .rdp files) and icon.
if [ -x "$root/usr/bin/nexus-remote" ]; then
  data="$src/apps/nexus-remote/data"
  install -D -m 644 "$data/org.nexusos.RemoteDesktop.desktop" "$root/usr/share/applications/org.nexusos.RemoteDesktop.desktop"
  install -D -m 644 "$data/org.nexusos.RemoteDesktop.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.RemoteDesktop.svg"
fi
# Our file manager: menu entry, icon, folders open with it, and it answers
# "show in folder".
if [ -x "$root/usr/bin/nexus-files" ]; then
  data="$src/apps/nexus-files/data"
  install -D -m 644 "$data/org.nexusos.Files.desktop" "$root/usr/share/applications/org.nexusos.Files.desktop"
  install -D -m 644 "$data/org.nexusos.Files.svg" "$root/usr/share/icons/hicolor/scalable/apps/org.nexusos.Files.svg"
  install -D -m 644 "$data/org.freedesktop.FileManager1.service" "$root/usr/share/dbus-1/services/org.freedesktop.FileManager1.service"
  install -D -m 644 "$data/mimeapps.list" "$root/etc/xdg/mimeapps.list"
fi

chroot "$root" locale-gen

# Screen sharing, and the questions before it.
if [ -x "$root/usr/bin/nexus-portal" ]; then
  data="$src/crates/nexus-portal/data"
  install -D -m 644 "$data/nexus.portal" "$root/usr/share/xdg-desktop-portal/portals/nexus.portal"
  install -D -m 644 "$data/nexusos-portals.conf" "$root/usr/share/xdg-desktop-portal/nexusos-portals.conf"
  name=org.freedesktop.impl.portal.desktop.nexus.service
  install -D -m 644 "$data/$name" "$root/usr/share/dbus-1/services/$name"
  install -D -m 644 "$data/nexus-portal.service" "$root/usr/lib/systemd/user/nexus-portal.service"
fi
# System sounds.
mkdir -p "$root/usr/share/sounds"
cp -r --no-preserve=ownership "$src/assets/sounds/nexusos" "$root/usr/share/sounds/"

# Our logo, under the name os-release gives it (LOGO=nexusos).
install -D -m 644 "$src/assets/logo/app-icon.svg" "$root/usr/share/icons/hicolor/scalable/apps/nexusos.svg"
install -D -m 644 "$src/assets/logo/mark-one-colour.svg" \
  "$root/usr/share/icons/hicolor/symbolic/apps/nexusos-symbolic.svg"
# Our fonts, for every program, and our defaults for GTK programs.
mkdir -p "$root/usr/share/fonts/truetype/nexusos"
cp "$src"/assets/fonts/*/*.ttf "$root/usr/share/fonts/truetype/nexusos/"
chroot "$root" fc-cache -s
chroot "$root" glib-compile-schemas /usr/share/glib-2.0/schemas

# Zsh first: the login shell of root and of every account made later. /bin/sh
# stays dash and bash stays installed.
cat >>"$root/etc/zsh/zshrc" <<'ZSH'

# NexusOS features. ~/.zshrc runs after this and wins.
for _nexus_file in /usr/share/nexus/zsh/*.zsh(N); do source $_nexus_file; done
unset _nexus_file
ZSH
for pair in etc/adduser.conf:DSHELL etc/default/useradd:SHELL; do
  file="$root/${pair%:*}" key="${pair#*:}"
  if grep -q "^#\? *$key=" "$file" 2>/dev/null; then
    sed -i "s|^#\? *$key=.*|$key=/usr/bin/zsh|" "$file"
  else
    echo "$key=/usr/bin/zsh" >>"$file"
  fi
done
chroot "$root" usermod --shell /usr/bin/zsh root
# Database for the "which package has this command" answer.
chroot "$root" apt-get update -q
chroot "$root" update-command-not-found
# Printing: CUPS listens on its socket only, shares nothing and starts when a
# program asks it something.
if chroot "$root" dpkg-query -W -f='${db:Status-Status}' cups-browsed 2>/dev/null | grep -qx installed; then
  echo "ERROR: cups-browsed is in the image"; exit 1
fi
sed -i -e '/^\s*\(Listen localhost:631\|Port 631\|Browsing \|BrowseLocalProtocols\|DefaultShared\|WebInterface\)/d' \
  -e '1i Browsing No\nDefaultShared No\nWebInterface No' "$root/etc/cups/cupsd.conf"
grep -q '^Listen /run/cups/cups.sock' "$root/etc/cups/cupsd.conf"
chroot "$root" systemctl disable cups.service cups.path cups.socket
chroot "$root" systemctl enable cups.socket
chroot "$root" systemctl enable nftables.service apparmor.service greetd.service \
  nexus-live-setup.service nexus-boot-report.service \
  nexus-splash-local-fs.service nexus-splash-sysinit.service \
  nexus-splash-basic.service nexus-splash-user-sessions.service \
  nexus-splash-quit.service nexus-splash-fail.service nexus-splash-shutdown.service nexus-splash-end.service
# greetd owns the first console.
chroot "$root" systemctl mask getty@tty1.service
chroot "$root" systemctl set-default graphical.target
# The boot menu's entries without their text (see the script).
chroot "$root" dpkg-divert --add --rename --divert /usr/share/grub/10_linux.debian /etc/grub.d/10_linux
install -m 755 "$root/usr/share/nexus/splash/10_linux" "$root/etc/grub.d/10_linux"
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

# GParted starts through our helper, or root could not open its window. The
# copy in /usr/local goes before the package's own and survives its updates.
if [ -f "$root/usr/share/applications/gparted.desktop" ]; then
  mkdir -p "$root/usr/local/share/applications"
  sed 's|^Exec=.*|Exec=/usr/libexec/nexus/gparted %f|' "$root/usr/share/applications/gparted.desktop" \
    >"$root/usr/local/share/applications/gparted.desktop"
fi
