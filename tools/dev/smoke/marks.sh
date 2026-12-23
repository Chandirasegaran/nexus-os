#!/usr/bin/env bash
# The in-use marks and the chooser window, dark and light: the pill beside the
# status icons, its list, Stop sharing from the keyboard, the dot over a full
# screen window, and none of it in what is shared.
source "$(dirname "$0")/lib.sh"

xdp=/usr/libexec/xdg-desktop-portal
if [[ ! -x $xdp ]] || ! command -v pipewire wireplumber gst-launch-1.0 >/dev/null; then
    pass "skipped: no xdg-desktop-portal, PipeWire or GStreamer here"
    exit 0
fi

data="$root/crates/nexus-portal/data"
mkdir -p "$XDG_RUNTIME_DIR/portals" "$XDG_CONFIG_HOME/nexus"
cp "$data/nexus.portal" "$data/nexusos-portals.conf" "$XDG_RUNTIME_DIR/portals/"
export XDG_CURRENT_DESKTOP=NexusOS XDG_DESKTOP_PORTAL_DIR="$XDG_RUNTIME_DIR/portals"
export NEXUS_VIDEO_DIR="$XDG_RUNTIME_DIR/video"
mkdir -p "$NEXUS_VIDEO_DIR"

pipewire >"$out/pipewire.log" 2>&1 &
sleep 0.5
wireplumber >"$out/wireplumber.log" 2>&1 &
sleep 0.5

windows_count() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }
newest() { ls -t "$out"/$1-*.png 2>/dev/null | head -n 1; }

for theme in dark light; do
    printf '[appearance]\ndark = %s\n' "$([[ $theme == dark ]] && echo true || echo false)" \
        >"$XDG_CONFIG_HOME/nexus/settings.toml"
    start_comp "$theme" NEXUS_TEST_CAPTURE=0
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-portal" >"$out/portal-$theme.log" 2>&1 &
    portal_pid=$!
    env WAYLAND_DISPLAY="$sock" "$xdp" >"$out/xdp-$theme.log" 2>&1 &
    xdp_pid=$!
    start_shell
    open_foot 1 -W 60x16

    mkfifo "$XDG_RUNTIME_DIR/$theme.in"
    python3 "$root/tools/dev/smoke/portal_client.py" share 3 2 \
        <"$XDG_RUNTIME_DIR/$theme.in" >"$out/client-$theme.log" 2>&1 &
    exec {to}>"$XDG_RUNTIME_DIR/$theme.in"
    expect "chooser window" 2 windows_count
    sleep 2
    shot "$theme-chooser"
    key Tab Tab Return
    sleep 0.3
    shot "$theme-chooser-windows"
    key shift+Tab Return
    sleep 0.3
    key Tab Tab Return
    wait_for "$out/client-$theme.log" '^node '
    echo "stream $out/$theme-stream-%03d.png" >&"$to"
    sleep 1
    shot "$theme-pill-named"
    sleep 3
    shot "$theme-pill"
    pass "$theme: chooser and pill"

    # The pill is on the screen but not in the picture that is shared.
    cp "$(newest "$theme-stream")" "$out/$theme-shared.png"
    [[ $(differ_in 500x40+780+0 "$theme-pill" "$theme-shared") -gt 100 ]] ||
        fail "$theme: the shared picture shows the mark"
    pass "$theme: the mark is not in the shared picture"

    key super+shift+i
    sleep 1.5
    shot "$theme-list"
    # The first button is "Stop sharing".
    key Tab Return
    wait_for "$out/client-$theme.log" '^closed$'
    key Escape
    sleep 1
    shot "$theme-after"
    pass "$theme: Stop sharing from the list, by keyboard"

    # A full screen window: only a dot.
    open_foot 2 -F
    fs_pid=$foot_pid
    : >"$NEXUS_VIDEO_DIR/video0"
    sleep 0.3
    python3 -c 'import sys,time; f=open(sys.argv[1]); time.sleep(6)' "$NEXUS_VIDEO_DIR/video0" &
    cam=$!
    sleep 1.5
    shot "$theme-camera"
    wait $cam

    exec {to}>&-
    kill "$shell_pid" "$foot_pid" "$fs_pid" "$portal_pid" "$xdp_pid" 2>/dev/null || true
    sleep 0.5
    stop_comp
done

# Dark on the left, light on the right (montage would need a system font).
rows=()
for n in chooser chooser-windows list pill; do
    convert "$out/dark-$n.png" "$out/light-$n.png" -resize 640x400 -bordercolor '#777777' \
        -border 4 +append "$out/row-$n.png"
    rows+=("$out/row-$n.png")
done
convert "${rows[@]}" -append "$out/montage.png"
pass "montage in $out/montage.png"
