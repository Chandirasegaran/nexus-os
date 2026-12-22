#!/usr/bin/env bash
set -euo pipefail

# NexusOS ISO builder (run on Debian host with `live-build` installed)
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
echo "==> Building NexusOS Rust workspace (release)"
(cd "$ROOT" && cargo build --workspace --release)

echo "==> Installing configs and binaries into live-build chroot overlay"
OUT="$ROOT/distro/live-build/config/includes.chroot"
mkdir -p "$OUT/usr/bin" "$OUT/etc/greetd" "$OUT/etc/nftables.d" "$OUT/usr/share/wayland-sessions" "$OUT/usr/share/icons/NexusOS-Fluent"
cp "$ROOT/config/greetd/config.toml" "$OUT/etc/greetd/config.toml"
cp "$ROOT/config/security/nftables.conf" "$OUT/etc/nftables.conf"
cp "$ROOT/config/wayland-sessions/nexusos.desktop" "$OUT/usr/share/wayland-sessions/nexusos.desktop"
cp -r "$ROOT/assets/icons/"* "$OUT/usr/share/icons/NexusOS-Fluent/"

for bin in nexus-greeter nexus-taskbar nexus-launcher nexus-control-center nexus-notifications nexus-session nexus-files nexus-terminal nexus-calc nexus-taskman nexus-settings nexus-accessories nexus-drivers nexus-installer; do
  if [[ -f "$ROOT/target/release/$bin" ]]; then
    cp "$ROOT/target/release/$bin" "$OUT/usr/bin/$bin"
  fi
done

echo "==> Ready for: sudo lb config && sudo lb build (in distro/live-build)"
