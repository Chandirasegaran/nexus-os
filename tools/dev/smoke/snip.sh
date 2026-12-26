#!/usr/bin/env bash
# The Snipping Tool: the frozen screen, every way of choosing, what lands on the
# clipboard and in Pictures, and the lock ending it. Real keys and clicks.
source "$(dirname "$0")/lib.sh"
export XDG_DATA_HOME=$HOME/data NEXUS_SNIP_TRACE=$XDG_RUNTIME_DIR/snip.trace
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
snip=$bin/nexus-snip
shots=$HOME/Pictures/Screenshots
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

# open [args...]: start it and wait until the bar is drawn.
open() {
    : >"$NEXUS_SNIP_TRACE"
    env WAYLAND_DISPLAY="$sock" "$snip" "$@" >>"$out/snip.log" 2>&1 &
    snip_pid=$!
    wait_for "$NEXUS_SNIP_TRACE" '^ready '
    sleep 0.3
}
# The file of the snip just taken.
taken() {
    wait_for "$NEXUS_SNIP_TRACE" '^taken '
    file=$(sed -n 's/^taken //p' "$NEXUS_SNIP_TRACE")
    wait "$snip_pid" || fail "nexus-snip failed"
}
# Where a button of the bar beside the held rectangle is.
held() { sed -n 's/^held .*\b'"$1"'=\([0-9]*\),\([0-9]*\).*/\1 \2/p' "$NEXUS_SNIP_TRACE" | tail -n 1; }
size_of() { identify -format '%wx%h' "$1"; }
same() { # want.png got.png what
    local n
    n=$(compare -metric AE "$1" "$2" null: 2>&1) || true
    [[ $n == 0 ]] || fail "$3: $n pixels differ"
}

start_comp a NEXUS_LOCKER="$bin/nexus-lock"
open_foot 1 -o colors.background=203050 -o colors.foreground=f0d060
WAYLAND_DISPLAY="$sock" grim -g "200,300 240x130" "$out/want.png"

# By mouse.
open
grep -q '^dimmed' "$NEXUS_SNIP_TRACE" || fail "no first frame"
shot picker-dark
# Drawn too small and in the wrong place on purpose: nothing is taken yet.
drag 260 340 400 400 selecting
wait_for "$NEXUS_SNIP_TRACE" '^held '
sleep 0.5
! grep -q '^taken' "$NEXUS_SNIP_TRACE" || fail "taken before it could be sized"
shot held
# By the corner at the top left, then the side on the right, then the whole.
drag 260 340 210 310
drag 400 360 450 360
drag 450 400 450 440
drag 330 370 320 360
shot held-sized
# A side drawn over its opposite and back leaves it as it was.
move 200 360
xdotool mousedown 1
for x in 300 460 500 460 300 200; do move $x 360; done
xdotool mouseup 1
click $(held Take)
taken
[[ $(size_of "$file") == 240x130 ]] || fail "rectangle is $(size_of "$file")"
[[ $file == "$shots"/*.png ]] || fail "not saved in Pictures: $file"
same "$out/want.png" "$file" "rectangle"
# The clipboard is the file, byte for byte, after the picker is gone.
WAYLAND_DISPLAY="$sock" timeout 10 wl-paste -t image/png >"$out/clip.png" || fail "nothing to paste"
cmp "$out/clip.png" "$file" || fail "the clipboard is not the picture"
holder=$(mine nexus-snip)
[[ $(wc -w <<<"$holder") == 1 ]] || fail "one holder wanted: $holder"
WAYLAND_DISPLAY="$sock" wl-copy something
expect "holder gone after another copy" "" mine nexus-snip
# A double click inside takes it too.
open
key r
drag 200 300 440 430
wait_for "$NEXUS_SNIP_TRACE" '^held '
move 300 360
xdotool click --repeat 2 --delay 80 1
taken
same "$out/want.png" "$file" "double click"
WAYLAND_DISPLAY="$sock" wl-copy something
pass "rectangle by mouse, moved and sized before it is taken: exact pixels, saved, copied, holder leaves ($(grep dimmed "$NEXUS_SNIP_TRACE"))"

# Window.
read -r x y w h < <(rect 1)
open
key w
click $((x + w / 2)) $((y + h / 2))
taken
[[ $(size_of "$file") == "${w}x$h" ]] || fail "window is $(size_of "$file"), wanted ${w}x$h"
pass "window"
# The last shape is kept: a new start is at Window.
grep -q '"shape":"window"' "$XDG_CONFIG_HOME/nexus/snip.json" || fail "shape not remembered"

# By keyboard alone.
open
key r
key Right
key Right
key shift+Down
key Return
taken
[[ $(size_of "$file") == 640x410 ]] || fail "keyboard: $(size_of "$file")"
WAYLAND_DISPLAY="$sock" grim -g "330,200 640x410" "$out/want-keys.png"
same "$out/want-keys.png" "$file" "keyboard rectangle"
# Tab reaches the bar; Enter presses (the fourth button: Window).
open
key Tab Tab Tab Tab
key Return
# An arrow leaves the bar; Enter then takes the window.
key Right
key Return
taken
[[ $(size_of "$file") == "${w}x$h" ]] || fail "Tab and Enter did not press Window: $(size_of "$file")"
pass "keyboard alone"

# Full screen, and Escape.
open --full
key Return
taken
[[ $(size_of "$file") == 1280x800 ]] || fail "full: $(size_of "$file")"
before=$(ls "$shots" | wc -l)
open
key Escape
wait "$snip_pid" || fail "Escape"
[[ $(ls "$shots" | wc -l) == "$before" ]] || fail "Escape took a picture"
pass "full screen and Escape"

# The lock ends it.
open
msg action lock >/dev/null
wait_for "$NEXUS_SNIP_TRACE" '^stopped'
expect "picker gone at lock" gone sh -c "kill -0 $snip_pid 2>/dev/null && [ \"\$(cut -d' ' -f3 /proc/$snip_pid/stat)\" != Z ] || echo gone"
[[ $(ls "$shots" | wc -l) == "$before" ]] || fail "a picture at lock"
# And nothing starts while locked.
: >"$NEXUS_SNIP_TRACE"
env WAYLAND_DISPLAY="$sock" timeout 10 "$snip" >"$out/locked.log" 2>&1 || true
! grep -q '^ready' "$NEXUS_SNIP_TRACE" || fail "a picker while locked"
pass "lock ends it"

# Quick markup: a pen stroke on the frozen screen, then Save.
spot() { sed -n 's/^marking .*\b'"$1"'=\([0-9]*\),\([0-9]*\).*/\1 \2/p' "$NEXUS_SNIP_TRACE" | head -n 1; }
# Not stop_comp: the lock program complains aloud when its compositor goes.
kill -TERM "$comp_pid"
wait "$comp_pid" || fail "compositor did not exit cleanly"
for p in $(mine nexus-lock); do kill "$p" 2>/dev/null || true; done
start_comp m
open_foot 1 -o colors.background=203050 -o colors.foreground=f0d060
rm -f "$XDG_CONFIG_HOME/nexus/snip.json"
open
key q
key r
drag 200 300 600 500
wait_for "$NEXUS_SNIP_TRACE" '^marking '
! grep -q '^taken' "$NEXUS_SNIP_TRACE" || fail "taken before it was finished"
drag 250 420 500 420
shot marking
click $(spot Save)
taken
[[ $(size_of "$file") == 400x200 ]] || fail "marked up: $(size_of "$file")"
[[ $(convert "$file" -format '%[hex:p{150,120}]' info: | cut -c1-6) == E53935 ]] || fail "no pen stroke in the file"
grep -q '"markup":true' "$XDG_CONFIG_HOME/nexus/snip.json" || fail "markup not remembered"
pass "quick markup"
# The colour picker: a click copies the number.
open
key c
click 900 600
wait_for "$NEXUS_SNIP_TRACE" '^colour #[0-9A-F]{6}$'
wait "$snip_pid" || fail "colour picker"
want=$(WAYLAND_DISPLAY="$sock" grim -g "900,600 1x1" - | convert - -format '%[hex:p{0,0}]' info: | cut -c1-6)
expect "colour on the clipboard" "#$want" env WAYLAND_DISPLAY="$sock" timeout 5 wl-paste -n
WAYLAND_DISPLAY="$sock" wl-copy done
pass "colour picker #$want"

# The editor: the cover and the blur take the pixels out of the saved file.
rm -f "$XDG_CONFIG_HOME/nexus/snip.json"
export NEXUS_SNIP_DEBUG=$XDG_RUNTIME_DIR/snip.sock
dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_SNIP_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() { dbg state | python3 -c 'import json,sys; a=json.load(sys.stdin)["windows"][-1]["app"]; print(eval(sys.argv[1]))' "$1"; }
# Something to hide: lines of small print over the whole screen.
open_foot 2 --maximized -o colors.background=ffffff -o colors.foreground=000000 \
    sh -c 'for i in $(seq 60); do t="card 4111 $i secret words to be hidden"; echo "$t $t $t $t"; done; sleep 100'
WAYLAND_DISPLAY="$sock" grim "$out/plain.png"
# Save writes over the opened file: keep the original to compare with.
cp "$out/plain.png" "$out/original.png"
env WAYLAND_DISPLAY="$sock" "$snip" --standalone --open "$out/plain.png" >>"$out/editor.log" 2>&1 &
editor=$!
expect "editor open" 0 st 'a["marks"]'
sleep 0.5
shot editor-dark
key x
key Return
expect "one mark" 1 st 'a["marks"]'
key ctrl+s
expect "saved" False st 'a["changed"]'
file=$(st 'a["file"]')
[[ $(convert "$file" -crop 400x200+440+300 +repage -format '%k %[hex:p{0,0}]' info: | cut -c1-8) == "1 101010" ]] || fail "cover leaves something"
[[ $(size_of "$file") == 1280x800 ]] || fail "saved size"
key ctrl+z
key b
key Return
key ctrl+s
expect "saved again" False st 'a["changed"]'
convert "$out/original.png" -crop 640x400+320+200 +repage "$out/before-blur.png"
convert "$file" -crop 640x400+320+200 +repage "$out/after-blur.png"
darkest() { convert "$out/$1.png" -colorspace gray -format '%[fx:int(255*minima)]' info:; }
(($(darkest before-blur) < 100)) || fail "nothing written where the blur goes"
(($(darkest after-blur) > 150)) || fail "blurred print is still dark: $(darkest after-blur)"
! compare -metric AE "$out/original.png" "$file" null: 2>/dev/null || fail "blur changed nothing"
echo "   editor at 1280x800: PSS $(pss "$editor") MB"
xdotool key ctrl+w
wait "$editor" || fail "editor did not close"
expect "nothing left" "" mine nexus-snip
pass "editor: cover and blur destroy the pixels in the file"
stop_comp

# The notice of one snip is taken away before the next picture.
start_comp n
start_shell
open_foot 1 -o colors.background=203050
# Where the notice will be, bottom right.
corner() { convert "$1" -crop 340x150+930+590 +repage "$2"; }
open --full
key Return
taken
# Until the popup is up.
for _ in $(seq 50); do
    WAYLAND_DISPLAY="$sock" grim "$out/with-note.png"
    corner "$out/with-note.png" "$out/corner-note.png"
    [[ $(compare -metric AE "$out/corner-note.png" <(corner "$file" png:-) null: 2>&1) == 0 ]] || break
    sleep 0.1
done
corner "$file" "$out/corner-first.png"
! compare -metric AE "$out/corner-note.png" "$out/corner-first.png" null: 2>/dev/null || fail "no popup to take away"
open --full
key Return
taken
corner "$file" "$out/corner-second.png"
same "$out/corner-first.png" "$out/corner-second.png" "our own notice is in the next picture"
pass "the notice is gone before the next picture"
kill "$shell_pid" "$foot_pid" 2>/dev/null || true
kill -TERM "$comp_pid"
wait "$comp_pid" || fail "compositor did not exit cleanly"
stray

# A delay: count first, then the picture.
start_comp d
open_foot 1 -o colors.background=203050
open
key d
key f
t0=$SECONDS
key Return
wait_for "$NEXUS_SNIP_TRACE" '^count 3'
! grep -q '^taken' "$NEXUS_SNIP_TRACE" || fail "taken before the count"
taken
((SECONDS - t0 >= 2)) || fail "no delay"
WAYLAND_DISPLAY="$sock" grim "$out/want-delay.png"
same "$out/want-delay.png" "$file" "after the delay (the count must be gone)"
pass "delay of 3 s"
stop_comp

# The key for a picture at once: saved with nothing to choose. The same command
# without the key shows the frozen screen and takes nothing by itself.
stray
start_comp now
open_foot 1 -o colors.background=204060 --maximized
start_shell PATH="$bin:$PATH" WAYLAND_DISPLAY="$sock"
rm -rf "$shots"
: >"$NEXUS_SNIP_TRACE"
key super+Print
wait_for "$NEXUS_SNIP_TRACE" '^taken '
file=$(sed -n 's/^taken //p' "$NEXUS_SNIP_TRACE")
[[ $file == "$shots"/* && $(size_of "$file") == 1280x800 ]] || fail "Win+PrintScreen: $file $(size_of "$file")"
grep -q '^ready ' "$NEXUS_SNIP_TRACE" && fail "Win+PrintScreen asked what to take"
[[ $(stat -c %a "$file") == 600 ]] || fail "others can read the picture"
open --now
sleep 1
[[ $(ls "$shots" | wc -l) == 1 ]] || fail "a picture without a key press"
key Escape
wait "$snip_pid" || fail "nexus-snip failed"
[[ $(ls "$shots" | wc -l) == 1 ]] || fail "a picture after Escape"
kill "$shell_pid"
pass "Win+PrintScreen saves at once, and only by the key"
stop_comp

# Two screens side by side, and a rectangle across both.
stray
start_comp two NEXUS_OUTPUTS=2
open_foot 1 -o colors.background=305020 --maximized
WAYLAND_DISPLAY="$sock" grim -g "540,300 200x100" "$out/want-two.png"
open
key r
drag 540 300 740 400
key Return
taken
same "$out/want-two.png" "$file" "across two screens"
open --full
key Return
taken
[[ $(size_of "$file") == 640x800 ]] || fail "one screen of two: $(size_of "$file")"
pass "two screens"
stop_comp

# A scale that is not whole: the screen's own pixels.
stray
start_comp scaled NEXUS_SCALE=1.25
open_foot 1 -o colors.background=402030
open --full
key Return
taken
[[ $(size_of "$file") == 1280x800 ]] || fail "full at 1.25: $(size_of "$file")"
WAYLAND_DISPLAY="$sock" grim "$out/want-scaled.png"
same "$out/want-scaled.png" "$file" "full screen at 1.25"
open
key r
drag 100 100 300 200
key Return
taken
[[ $(size_of "$file") == 200x100 ]] || fail "rectangle at 1.25: $(size_of "$file")"
convert "$out/want-scaled.png" -crop 200x100+100+100 +repage "$out/want-part.png"
same "$out/want-part.png" "$file" "rectangle at 1.25"
pass "scale 1.25"
stop_comp
