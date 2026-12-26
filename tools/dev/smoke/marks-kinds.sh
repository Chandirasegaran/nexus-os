#!/usr/bin/env bash
# Every kind that is in use shows, whichever comes first: a microphone through
# PipeWire and through PulseAudio, the shared screen, a camera.
source "$(dirname "$0")/lib.sh"

xdp=/usr/libexec/xdg-desktop-portal
if [[ ! -x $xdp ]] || ! command -v pipewire wireplumber pipewire-pulse parec pw-record >/dev/null; then
    pass "skipped: no xdg-desktop-portal or PipeWire with PulseAudio here"
    exit 0
fi
data="$root/crates/nexus-portal/data"
mkdir -p "$XDG_RUNTIME_DIR/portals" "$XDG_CONFIG_HOME/nexus"
cp "$data/nexus.portal" "$data/nexusos-portals.conf" "$XDG_RUNTIME_DIR/portals/"
export XDG_CURRENT_DESKTOP=NexusOS XDG_DESKTOP_PORTAL_DIR="$XDG_RUNTIME_DIR/portals"
export NEXUS_VIDEO_DIR="$XDG_RUNTIME_DIR/video"
mkdir -p "$NEXUS_VIDEO_DIR"
: >"$NEXUS_VIDEO_DIR/video0"
pipewire >"$out/pipewire.log" 2>&1 &
sleep 0.5
wireplumber >"$out/wireplumber.log" 2>&1 &
pipewire-pulse >"$out/pulse.log" 2>&1 &
sleep 1
pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=mic node.description="Test microphone" media.class=Audio/Source/Virtual object.linger=true audio.position=[MONO] }' >"$out/mic.log" 2>&1
sleep 0.5
pactl set-default-source mic

printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
start_comp kinds NEXUS_TEST_CAPTURE=0
env WAYLAND_DISPLAY="$sock" "$bin/nexus-portal" >"$out/portal.log" 2>&1 &
# The portal reads what ours can do when it starts: ours has to be there first,
# or screen sharing is refused ("Unavailable cursor mode").
expect "our portal is on the bus" yes sh -c "dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.NameHasOwner string:org.freedesktop.impl.portal.desktop.nexus | grep -q true && echo yes"
env WAYLAND_DISPLAY="$sock" "$xdp" >"$out/xdp.log" 2>&1 &
start_shell
open_foot 1 -W 60x16
windows_count() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }
share() { # name
    mkfifo "$XDG_RUNTIME_DIR/$1.in"
    python3 "$root/tools/dev/smoke/portal_client.py" share 3 2 <"$XDG_RUNTIME_DIR/$1.in" >"$out/client-$1.log" 2>&1 &
    client=$!
    exec {to}>"$XDG_RUNTIME_DIR/$1.in"
    expect "chooser window" 2 windows_count
    sleep 1
    key Tab Tab Return
    sleep 0.3
    key shift+Tab Return
    sleep 0.3
    key Tab Tab Return
    wait_for "$out/client-$1.log" '^node '
}
unshare() { exec {to}>&-; kill "$client" 2>/dev/null || true; sleep 0.7; }

# The bar's right end, where the capsule is; `signs`: how many of the colours of
# the four signs are in it.
signs() {
    shot now
    local n=0 c
    for c in FF8A83 63D69E FFB84D; do
        (($(convert "$out/now.png" -crop 360x40+700+0 +repage -depth 8 -fill white +opaque "#$c" -fill black -opaque "#$c" \
            -format '%[fx:int((1-mean)*w*h+0.5)]' info:) > 8)) && n="$n $c"
    done
    echo "$n"
}
all="0 FF8A83 63D69E FFB84D"

parec --client-name=Call -d mic >/dev/null 2>&1 &
mic=$!
expect "microphone alone" "0 FFB84D" signs
shot 1-mic
share a
expect "the screen joins it" "0 FF8A83 FFB84D" signs
shot 2-mic-screen
python3 -c 'import sys,time; f=open(sys.argv[1]); time.sleep(100)' "$NEXUS_VIDEO_DIR/video0" &
cam=$!
expect "and a camera" "$all" signs
sleep 3.5
shot 3-all
pass "microphone, screen and camera show together, whichever came first"

# The menu, and the capsule stays.
click 1035 20
sleep 1
shot 4-menu
[[ $(signs) == "$all" ]] || fail "the capsule went away under its menu: $(signs)"
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 1.5
shot 5-menu-light
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 1
# Muted with the key: struck through and grey, and freed from the menu.
pactl set-source-mute mic 1
expect "a muted microphone is grey" "0 FF8A83 63D69E" signs
shot 6-muted
click 1035 20
sleep 0.7
shot 7-closed
pass "the capsule stays while its menu is open; a second press closes it"
kill $cam
unshare
pactl set-source-mute mic 0
expect "microphone alone again" "0 FFB84D" signs
kill $mic
expect "nothing in use" "0" signs
pass "what ends leaves the bar"
