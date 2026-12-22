#!/usr/bin/env bash
set -euo pipefail

# NexusOS ISO builder (run on Debian host with `live-build` installed)
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
echo "==> Building NexusOS Rust workspace (release)"
(cd "$ROOT" && cargo build --workspace --release)

echo "==> Installing configs, Plymouth boot theme, system sounds, icons, and binaries into live-build overlay"
OUT="$ROOT/distro/live-build/config/includes.chroot"
mkdir -p \
  "$OUT/usr/bin" \
  "$OUT/etc/greetd" \
  "$OUT/etc/systemd/resolved.conf.d" \
  "$OUT/etc/apt/apt.conf.d" \
  "$OUT/etc/xdg/autostart" \
  "$OUT/usr/share/wayland-sessions" \
  "$OUT/usr/share/icons/NexusOS-Fluent" \
  "$OUT/usr/share/plymouth/themes/nexusos" \
  "$OUT/usr/share/sounds/nexusos"

cp "$ROOT/config/greetd/config.toml" "$OUT/etc/greetd/config.toml"
cp "$ROOT/config/security/nftables.conf" "$OUT/etc/nftables.conf"
cp "$ROOT/config/security/resolved-dot.conf" "$OUT/etc/systemd/resolved.conf.d/nexus-dot.conf"
cp "$ROOT/config/security/50unattended-upgrades-nexus" "$OUT/etc/apt/apt.conf.d/50unattended-upgrades-nexus"
cp "$ROOT/config/security/keyring-autostart.desktop" "$OUT/etc/xdg/autostart/nexus-keyring.desktop"
cp "$ROOT/config/wayland-sessions/nexusos.desktop" "$OUT/usr/share/wayland-sessions/nexusos.desktop"
cp -r "$ROOT/assets/icons/"* "$OUT/usr/share/icons/NexusOS-Fluent/"
cp -r "$ROOT/assets/plymouth/nexusos/"* "$OUT/usr/share/plymouth/themes/nexusos/"
cp -r "$ROOT/assets/sounds/nexusos/"* "$OUT/usr/share/sounds/nexusos/"

for bin in nexus-desktop-gui nexus-greeter nexus-taskbar nexus-launcher nexus-control-center nexus-notifications nexus-session nexus-files nexus-terminal nexus-calc nexus-taskman nexus-settings nexus-accessories nexus-drivers nexus-installer; do
  if [[ -f "$ROOT/target/release/$bin" ]]; then
    cp "$ROOT/target/release/$bin" "$OUT/usr/bin/$bin"
  fi
done

echo "==> Default kernel target: Linux 7.3 LTS (see config/kernel/kernel-manifest.toml)"
echo "==> Ready for: sudo lb config && sudo lb build (in distro/live-build)"
