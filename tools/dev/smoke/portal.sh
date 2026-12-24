#!/usr/bin/env bash
# Screen sharing and screenshots through the real portal, who may capture, and
# the list of what is in use. Needs xdg-desktop-portal and gstreamer's
# pipewiresrc (tools/dev/marks.Dockerfile).
source "$(dirname "$0")/lib.sh"

xdp=/usr/libexec/xdg-desktop-portal
if [[ ! -x $xdp ]] || ! command -v pipewire wireplumber gst-launch-1.0 >/dev/null; then
    pass "skipped: no xdg-desktop-portal, PipeWire or GStreamer here"
    exit 0
fi

data="$root/crates/nexus-portal/data"
mkdir -p "$XDG_RUNTIME_DIR/portals"
cp "$data/nexus.portal" "$data/nexusos-portals.conf" "$XDG_RUNTIME_DIR/portals/"
export XDG_CURRENT_DESKTOP=NexusOS XDG_DESKTOP_PORTAL_DIR="$XDG_RUNTIME_DIR/portals"
export NEXUS_VIDEO_DIR="$XDG_RUNTIME_DIR/video"
mkdir -p "$NEXUS_VIDEO_DIR"

pipewire >"$out/pipewire.log" 2>&1 &
sleep 0.5
wireplumber >"$out/wireplumber.log" 2>&1 &
sleep 0.5

# The real check of who may capture.
# Only a lock program the compositor starts itself may lock.
printf '#!/bin/sh\necho $$ >%q\nexec swaylock -c 223344\n' "$out/lock.pid" >"$out/locker.sh"
chmod +x "$out/locker.sh"
start_comp "" NEXUS_TEST_CAPTURE=0 NEXUS_OUTPUTS=2 NEXUS_LOCKER="$out/locker.sh"
WAYLAND_DISPLAY=$sock wayland-info >"$out/info.log" 2>&1
! grep -Eq 'screencopy|image_copy_capture|image_capture_source' "$out/info.log" ||
    fail "an ordinary program is offered capture"
! WAYLAND_DISPLAY=$sock grim "$out/stolen.png" 2>"$out/grim.log" || fail "grim could capture"
# Our own name, from another folder.
mkdir -p "$XDG_RUNTIME_DIR/fake"
cp "$(command -v wayland-info)" "$XDG_RUNTIME_DIR/fake/nexus-shell"
WAYLAND_DISPLAY=$sock "$XDG_RUNTIME_DIR/fake/nexus-shell" >"$out/fake.log" 2>&1
! grep -q image_copy_capture "$out/fake.log" || fail "a look-alike is offered capture"
pass "only our own programs are offered screen capture"

env WAYLAND_DISPLAY="$sock" "$bin/nexus-portal" >"$out/portal.log" 2>&1 &
portal_pid=$!
env WAYLAND_DISPLAY="$sock" "$xdp" -v >"$out/xdp.log" 2>&1 &
# A "system" bus of our own, with a stand-in for GeoClue.
export DBUS_SYSTEM_BUS_ADDRESS
DBUS_SYSTEM_BUS_ADDRESS=$(dbus-daemon --session --fork --print-address)
python3 -m dbusmock --system org.freedesktop.GeoClue2 /org/freedesktop/GeoClue2/Manager \
    org.freedesktop.GeoClue2.Manager >"$out/geoclue.log" 2>&1 &
sleep 1
python3 -I "$root/tools/dev/smoke/geoclue_mock.py" start
env WAYLAND_DISPLAY="$sock" "$bin/examples/inuse" >"$out/inuse.log" 2>&1 &
sleep 1.5

open_foot 1 -W 40x10

# share NAME TYPES PERSIST [TOKEN]: a client in the background.
declare -A to
share() {
    local n="$1" fd
    shift
    mkfifo "$XDG_RUNTIME_DIR/$n.in"
    python3 "$root/tools/dev/smoke/portal_client.py" share "$@" \
        <"$XDG_RUNTIME_DIR/$n.in" >"$out/$n.log" 2>&1 &
    exec {fd}>"$XDG_RUNTIME_DIR/$n.in"
    to[$n]=$fd
}
tell() { echo "$2" >&"${to[$1]}"; }
in_use() { tail -n 1 "$out/inuse.log" | python3 -c 'import json,sys; print(*[u["kind"]+":"+u["name"] for u in json.loads(sys.stdin.read() or "[]")], sep=",")'; }
share_id() { tail -n 1 "$out/inuse.log" | python3 -c 'import json,sys; print(json.loads(sys.stdin.read())[0]["actions"][0]["share"])'; }
windows_count() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }
newest() { ls -t "$out"/$1-*.png 2>/dev/null | head -n 1; }
stamps() { ls -l --time-style=+%s.%N "$out"/$1-*.png; }
red() { [[ $(colour "$1" "$2" "$3") =~ ^E[56]3[89]3[56]$ ]]; }

# 1. The whole screen.
share a 3 2
expect "chooser window" 2 windows_count
sleep 1.5
shot chooser
# Two screens here: Tab past the two tabs to the first picture.
key Tab Tab Tab
shot chooser-focus
key Return
wait_for "$out/a.log" '^node '
read -r _ node w h type <<<"$(grep '^node ' "$out/a.log")"
[[ "$w $h $type" == "640 800 1" ]] || fail "stream: $w x $h type $type"
expect "in-use list" "screen:python3.13" in_use
pass "a screen is shared through the portal ($w x $h, node $node)"

tell a "stream $out/screen-%03d.png"
sleep 2
[[ -n $(newest screen) ]] || fail "no picture arrived"
[[ $(identify -format '%wx%h' "$(newest screen)") == 640x800 ]] || fail "picture size"
pass "PipeWire delivers pictures of it"
sleep 0.5
shot shared-frame
red shared-frame 1 400 || fail "no red frame: $(colour shared-frame 1 400)"
[[ $(convert "$(newest screen)" -format '%[hex:p{1,400}]' info: | cut -c1-6) != E5* ]] ||
    fail "the red frame is in the shared picture"
pass "a red frame marks the shared screen and is not shared"

# Idle: nothing changes on screen, nothing is drawn or sent.
sleep 1
before=$(stat_of frames)
files=$(stamps screen)
sleep 3
[[ $(stat_of frames) == "$before" ]] || fail "frames while idle and sharing: $before -> $(stat_of frames)"
[[ $(stamps screen) == "$files" ]] || fail "pictures sent while idle"
pass "a still screen costs no frames while shared"

"$bin/examples/inuse" "{\"do\":\"stop-sharing\",\"share\":$(share_id)}"
wait_for "$out/a.log" '^closed$'
expect "list after Stop" "" in_use
sleep 0.5
shot stopped
! red stopped 1 400 || fail "the frame stayed"
pass "Stop sharing ends the session and clears the mark"

# "Don't ask again" was not switched on, so there is no token to restore from.
grep -q '^token -$' "$out/a.log" || fail "a token without the person asking for one"

# The backend's own interfaces are on the bus too: only the real frontend is
# answered. Forged restore data or "already allowed" would otherwise do.
direct() {
    gdbus call --session -d org.freedesktop.impl.portal.desktop.nexus \
        -o /org/freedesktop/portal/desktop -m "org.freedesktop.impl.portal.$1" \
        "${@:2}" 2>&1
}
direct Screenshot.Screenshot /org/freedesktop/portal/desktop/request/1_1/x "" "" \
    "{'permission_store_checked': <true>}" >"$out/direct.log" || true
grep -q '^(uint32 2,' "$out/direct.log" || fail "a direct screenshot: $(cat "$out/direct.log")"
direct ScreenCast.CreateSession /org/freedesktop/portal/desktop/request/1_1/y \
    /org/freedesktop/portal/desktop/session/1_1/y "" "{}" >"$out/direct.log" || true
grep -q '^(uint32 2,' "$out/direct.log" || fail "a direct share: $(cat "$out/direct.log")"
pass "calls that skip the portal frontend are refused"

# Settings: dark mode and accent, and the change as it happens.
setting() {
    gdbus call --session -d org.freedesktop.portal.Desktop -o /org/freedesktop/portal/desktop \
        -m org.freedesktop.portal.Settings.ReadOne org.freedesktop.appearance "$1"
}
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
expect "dark" "(<uint32 1>,)" setting color-scheme
gdbus monitor --session -d org.freedesktop.portal.Desktop >"$out/settings.log" 2>&1 &
wait_for "$out/settings.log" "is owned by"
printf '[appearance]\ndark = false\naccent = "#FF0000"\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
expect "light" "(<uint32 2>,)" setting color-scheme
expect "accent" "(<(1.0, 0.0, 0.0)>,)" setting accent-color
wait_for "$out/settings.log" "SettingChanged.*color-scheme"
rm "$XDG_CONFIG_HOME/nexus/settings.toml"
pass "apps follow dark mode and accent, live"

# 2. One window, and closing it ends the share.
share b 2 0
expect "chooser window" 2 windows_count
sleep 1.5
shot chooser-windows
key Tab Return
wait_for "$out/b.log" '^node '
read -r _ node w h type <<<"$(grep '^node ' "$out/b.log")"
[[ $type == 2 ]] || fail "not a window: $type"
tell b "stream $out/window-%03d.png"
sleep 2
[[ $(identify -format '%wx%h' "$(newest window)") == "${w}x$h" ]] || fail "window picture size"
pass "one window is shared ($w x $h)"
msg close 1 >/dev/null
wait_for "$out/b.log" '^closed$'
expect "list after the window closed" "" in_use
pass "closing the shared window ends the share"

# 3. A screen that is unplugged.
share c 1 0
expect "chooser window" 1 windows_count
sleep 1.5
key Tab Tab Return
wait_for "$out/c.log" '^node '
shared=$(tail -n 1 "$out/inuse.log" | python3 -c 'import json,sys; print(json.loads(sys.stdin.read())[0]["target"])')
[[ $shared == winit-2 ]] || fail "expected the second screen, got $shared"
python3 - <<'PY'
import json, os, socket
s = socket.socket(socket.AF_UNIX)
s.connect(os.environ["NEXUS_SOCKET"])
screen = lambda name, on, x: dict(name=name, enabled=on, x=x, y=0, scale=1.0)
s.sendall((json.dumps({"cmd": "configure-outputs",
    "outputs": [screen("winit", True, 0), screen("winit-2", False, 640)]}) + "\n").encode())
print(s.recv(200).decode())
PY
wait_for "$out/c.log" '^closed$'
expect "list after unplug" "" in_use
pass "unplugging the shared screen ends the share"

# 4. Screenshot, asked interactively.
python3 "$root/tools/dev/smoke/portal_client.py" shot 1 >"$out/shot.log" 2>&1 &
expect "chooser window" 1 windows_count
sleep 1.5
key Return
wait_for "$out/shot.log" '^shot '
grep -q '^shot 0 file://' "$out/shot.log" || fail "screenshot: $(cat "$out/shot.log")"
picture=$(ls "$HOME"/Pictures/Screenshots/*.png | head -n 1)
cp "$picture" "$out/screenshot.png"
pass "a screenshot is saved ($(identify -format '%wx%h' "$picture"))"

# 5. Microphone and camera, with stand-ins.
pw-cli -m create-node adapter '{ factory.name=support.null-audio-sink node.name=fake-mic media.class=Audio/Source/Virtual object.linger=true audio.position=[MONO] }' >"$out/mic-node.log" 2>&1 &
sleep 1
pw-record --target fake-mic "$out/rec.wav" >"$out/record.log" 2>&1 &
rec_pid=$!
expect "microphone in use" "microphone:pw-cat" in_use
pass "a program recording from the microphone is listed"
kill $rec_pid
expect "microphone released" "" in_use
: >"$NEXUS_VIDEO_DIR/video0"
sleep 0.5
python3 -c 'import sys,time; f=open(sys.argv[1]); time.sleep(3)' "$NEXUS_VIDEO_DIR/video0" &
cam_pid=$!
expect "camera in use" "camera:python3.13" in_use
wait $cam_pid
expect "camera released" "" in_use
pass "a program that opens the camera device is listed, and leaves the list"

# Location: our agent asks, and the list shows who got it.
python3 -I "$root/tools/dev/smoke/geoclue_mock.py" ask org.example.Map >"$out/geo.log" 2>&1 &
expect "location question" 1 windows_count
sleep 1.5
shot location-question
key Tab Tab Return
wait_for "$out/geo.log" '^allowed$'
python3 -I "$root/tools/dev/smoke/geoclue_mock.py" use 1
expect "location in use" "location:org.example.Map" in_use
python3 -I "$root/tools/dev/smoke/geoclue_mock.py" use 0
expect "location released" "" in_use
pass "location: asked once, listed while in use"

# 6. Locked: nothing is shared.
open_foot 2 -W 40x10
share d 1 0
expect "chooser window" 2 windows_count
sleep 1.5
key Return
wait_for "$out/d.log" '^node '
tell d "stream $out/lock-%03d.png"
sleep 1.5
msg action lock >/dev/null
wait_for "$log" ' locked'
sleep 1
files=$(stamps lock)
sleep 2
[[ $(stamps lock) == "$files" ]] || fail "pictures were sent while locked"
pass "nothing is captured while the screen is locked"
kill -USR1 "$(cat "$out/lock.pid")"
tell d close
wait_for "$out/d.log" 'closed-by-us'
expect "list after the program closed it" "" in_use

# 7. Nothing left over once sharing is over.
sleep 1.5
before=$(stat_of frames)
sleep 3
[[ $(stat_of frames) == "$before" ]] || fail "frames after sharing ended"
alive "after sharing"
kill -0 $portal_pid || fail "the portal died"
pass "no frames once nothing is shared"
stop_comp
