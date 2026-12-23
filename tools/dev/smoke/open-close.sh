#!/usr/bin/env bash
# Open and close animations, survival, moving by title bar and Win+drag.
source "$(dirname "$0")/lib.sh"

start_comp slow NEXUS_MOTION_SLOW=10
sleep 0.5
move 5 5
shot empty
client foot -o cursor.blink=no >"$out/foot1.log" 2>&1 &
foot1=$!
wait_for "$log" 'window opened id=1 '
sleep 0.15
shot opening
sleep 2.6
shot open
(($(differ empty open) > 100000)) || fail "foot window did not appear"
(($(differ opening open) > 1000)) || fail "no visible open animation"
pass "foot window appears ($(differ empty open) pixels changed)"

kill -KILL "$foot1"
wait_for "$log" 'window closed id=1'
sleep 0.3
shot closing
sleep 2
shot closed
alive "after client SIGKILL"
(($(differ closing open) > 1000)) || fail "close animation not visible (same as open)"
(($(differ closing empty) > 1000)) || fail "close animation not visible (already empty)"
(($(differ closed empty) < 50)) || fail "window left something behind after closing"
for kind in open close; do
    n=$(grep -c "anim id=1 kind=\"$kind\"" "$log") || true
    ((n >= 10)) || fail "only $n '$kind' animation frames logged"
done
pass "open and close animations visible mid-way; survives SIGKILL; screen returns to empty"
stop_comp

start_comp fast
open_foot 1
read -r x y w h <<<"$(rect 1)"
[[ $(field 1 decorated) == true ]] || fail "foot has no title bar"
shot window
drag $((x + 100)) $((y + 20)) $((x + 250)) $((y + 100))
expect "title bar drag" "$((x + 150))" field 1 rect.x
expect "title bar drag" "$((y + 80))" field 1 rect.y
xdotool keydown super
drag $((x + 350)) $((y + 300)) $((x + 200)) $((y + 220))
xdotool keyup super
expect "Win+drag" "$x" field 1 rect.x
pass "title bar drag and Win+drag move the window"
key alt+F4
wait_for "$log" 'window closed id=1'
pass "Alt+F4 closes the focused window"
stop_comp
pass "compositor exits cleanly on SIGTERM"
