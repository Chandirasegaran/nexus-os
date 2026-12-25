# Settings' "Choose…" for the wallpaper opens our file window through the
# portal and takes its answer.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
. "$(dirname "${BASH_SOURCE[0]}")/settings.bash"
export NEXUS_PORTAL_FILES_DEBUG="$XDG_RUNTIME_DIR/picker-debug.sock"
mkdir -p "$XDG_RUNTIME_DIR/portals" "$HOME/Pictures"
cp "$root/crates/nexus-portal/data/nexus.portal" "$root/crates/nexus-portal/data/nexusos-portals.conf" "$XDG_RUNTIME_DIR/portals/"
export XDG_CURRENT_DESKTOP=NexusOS XDG_DESKTOP_PORTAL_DIR="$XDG_RUNTIME_DIR/portals"
printf '[appearance]\ndark = true\n' >"$conf"
convert -size 64x64 gradient:red-blue "$HOME/pick-me.png"
if [[ ! -x /usr/libexec/xdg-desktop-portal ]]; then
    echo "SKIP [$name]: no xdg-desktop-portal here"
    exit 0
fi
start_comp a
env WAYLAND_DISPLAY="$sock" "$bin/nexus-portal" >"$out/portal.log" 2>&1 &
env WAYLAND_DISPLAY="$sock" /usr/libexec/xdg-desktop-portal -v >"$out/xdp.log" 2>&1 &
sleep 1.5
start --page background --row wallpaper-file
key Return
for _ in $(seq 100); do [[ $(nwin) -ge 2 ]] && break; sleep 0.1; done
expect "the file window opens" 2 nwin
sleep 1.5; shot chooser
xdotool type --delay 40 "pick"; sleep 0.5; key Return
sleep 1.5; shot after
kept "the picture is the wallpaper" "$HOME/pick-me.png" wallpaper picture
stop_comp
pass "the file window chooses the wallpaper"
