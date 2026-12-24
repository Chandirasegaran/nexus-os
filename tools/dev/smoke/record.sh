#!/usr/bin/env bash
# The screen recorder: a short recording has frames at the right size and stops
# cleanly: by the same keys, by the lock, and before the disk is full.
export NEXUS_SMOKE_SCREEN=1920x1080x24
source "$(dirname "$0")/lib.sh"
export XDG_DATA_HOME=$HOME/data NEXUS_SNIP_TRACE=$XDG_RUNTIME_DIR/snip.trace
snip=$bin/nexus-snip
videos=$HOME/Videos/Recordings
# Only this scenario's programs: others run theirs at the same time.
mine() { # name
    local p
    for p in $(pgrep -x "$1" || true); do
        grep -qz "^XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR\$" "/proc/$p/environ" 2>/dev/null && echo "$p"
    done
    true
}
stray() { local p; for p in $(mine nexus-snip); do kill "$p" 2>/dev/null || true; done; }
trap 'stray; kill $(jobs -p) 2>/dev/null || true' EXIT

# record KEY [env...]: choose with KEY and Enter, wait until it records.
record() {
    local choose=$1
    shift
    : >"$NEXUS_SNIP_TRACE"
    env WAYLAND_DISPLAY="$sock" "$@" "$snip" --record >>"$out/snip.log" 2>&1 &
    snip_pid=$!
    wait_for "$NEXUS_SNIP_TRACE" '^ready '
    key "$choose"
    key Return
    wait_for "$NEXUS_SNIP_TRACE" '^recording '
}
ended() {
    wait_for "$NEXUS_SNIP_TRACE" '^recorded '
    file=$(sed -n 's/^recorded //p' "$NEXUS_SNIP_TRACE")
    wait "$snip_pid" || fail "the recorder failed"
    [[ -s $file && $file == "$videos"/*.webm ]] || fail "no file: $file"
    [[ -z $(find "$videos" -name '*unfinished*') ]] || fail "an unfinished file is left"
    [[ -z $(mine gst-launch-1.0) ]] || fail "the encoder is left running"
}
# Every frame as a picture in $out/frames; prints their number.
frames() {
    rm -rf "$out/frames"
    mkdir -p "$out/frames"
    gst-launch-1.0 -q filesrc location="$1" ! matroskademux ! vp8dec ! videoconvert ! \
        pngenc ! multifilesink location="$out/frames/%05d.png" >"$out/decode.log" 2>&1 ||
        fail "cannot decode: $(tail -n 3 "$out/decode.log")"
    ls "$out/frames" | wc -l
}
ticks() { awk '{print $14 + $15}' "/proc/$1/stat"; }

start_comp a NEXUS_LOCKER="$bin/nexus-lock"
# The nested screen made full HD, for the measurement.
xdotool windowsize --sync "$(xdotool search --name '^NexusOS$' | head -n 1)" 1920 1080
xdotool mousemove 960 540
size=1920x1080
expect "full HD" "1920 1080" sh -c "'$bin/nexus-msg' outputs | python3 -c 'import json,sys; r=json.load(sys.stdin)[\"outputs\"][0][\"rect\"]; print(r[\"w\"], r[\"h\"])'"
open_foot 1 -o colors.background=c02060 --maximized
record f
gst=$(mine gst-launch-1.0 | tail -n 1)
sleep 1
a=$(ticks "$snip_pid") a2=$(ticks "$gst")
c=$(ticks "$comp_pid")
t0=${EPOCHREALTIME}
# A terminal that keeps changing, for something to encode.
for i in $(seq 50); do
    xdotool type --delay 1 "echo line $i of the recording"
    xdotool key Return
    sleep 0.1
done
b=$(ticks "$snip_pid") b2=$(ticks "$gst")
c2=$(ticks "$comp_pid")
secs=$(awk -v a="$t0" -v b="$EPOCHREALTIME" 'BEGIN { print b - a }')
hz=$(getconf CLK_TCK)
awk -v a="$a" -v b="$b" -v e="$a2" -v f="$b2" -v c="$c" -v d="$c2" -v hz="$hz" -v s="$size" -v t="$secs" \
    'BEGIN { printf "   recorder %.2f + encoder %.2f cores, compositor %.2f cores, at %s over %.1f s\n", (b-a)/hz/t, (f-e)/hz/t, (d-c)/hz/t, s, t }'
echo "   recorder PSS $(pss "$snip_pid") MB, encoder PSS $(pss "$gst") MB"
# The same keys stop it.
env WAYLAND_DISPLAY="$sock" timeout 10 "$snip" --record || fail "second start"
ended
n=$(frames "$file")
((n >= 150)) || fail "only $n frames"
last=$out/frames/$(ls "$out/frames" | tail -n 1)
[[ $(identify -format '%wx%h' "$last") == "$size" ]] || fail "size $(identify -format '%wx%h' "$last"), screen $size"
read -r r g b < <(convert "$last" -format '%[fx:int(255*p{5,700}.r)] %[fx:int(255*p{5,700}.g)] %[fx:int(255*p{5,700}.b)]\n' info:)
((r > 170 && g < 60 && b > 75 && b < 120)) || fail "colour $r $g $b"
pass "recording stopped by the same keys: $n frames of $size"

# A window.
read -r _ _ w h < <(rect 1)
record w
sleep 1
env WAYLAND_DISPLAY="$sock" timeout 10 "$snip" --record || fail "second start"
ended
n=$(frames "$file")
((n >= 15)) || fail "only $n frames of the window"
pass "window recording, $(identify -format '%wx%h' "$out/frames/00000.png") of a ${w}x$h window"

# Little room left: it stops by itself and saves.
record f NEXUS_SNIP_MIN_FREE_MB=999999999
ended
(($(frames "$file") >= 1)) || fail "no frame before the disk was full"
pass "full disk stops and saves"

# The lock ends it.
record f
sleep 1
msg action lock >/dev/null
ended
(($(frames "$file") >= 10)) || fail "nothing before the lock"
[[ -z $(mine nexus-snip) ]] || fail "still running after the lock"
pass "lock ends it"

# The tile in quick settings starts the recorder as the keys do.
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[quick_settings]\ntiles = [{ name = "record", wide = true }]\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
: >"$NEXUS_SNIP_TRACE"
stop_comp
start_comp tile
start_shell PATH="$bin:$PATH" NEXUS_SNIP_TRACE="$NEXUS_SNIP_TRACE"
msg action quick-settings >/dev/null
sleep 1.5
shot tile
key Right
key Return
wait_for "$NEXUS_SNIP_TRACE" '^ready '
key Escape
pass "the Screen recording tile opens the recorder"
