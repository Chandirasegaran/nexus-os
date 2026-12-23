#!/usr/bin/env bash
# What programs ask of the window manager: their own pointer, their own title
# bars, drag icons, activation, idle notice; and always-on-top, reduced motion
# and minimizing to the task bar icon.
source "$(dirname "$0")/lib.sh"
probe="$bin/examples/probe"
# The id of the window with app id $1.
id_of() {
    msg windows | python3 -c 'import json,sys
print(next(w["id"] for w in json.load(sys.stdin)["windows"] if w["app_id"] == sys.argv[1]))' "$1"
}
top_id() { msg windows | python3 -c 'import json,sys; print(json.load(sys.stdin)["windows"][-1]["id"])'; }

start_comp
client "$probe" window >"$out/probe.log" 2>&1 &
probe_pid=$!
wait_for "$out/probe.log" '^ready'
sleep 0.6
id=$(id_of probe0)
[[ $(field "$id" decorated) == false ]] || fail "a window with its own frame got ours too"
read -r x y w h <<<"$(rect "$id")"
move 100 100
move $((x + 150)) $((y + 100))
sleep 0.3
shot cursor
[[ $(pixel cursor $((x + 153)) $((y + 103))) == FF00FF* ]] || fail "the client's pointer is not shown"
pass "the client's own pointer is shown"

drag $((x + 100)) $((y + 10)) $((x + 250)) $((y + 90))
expect "move by the client's title bar" "$((x + 150))" field "$id" rect.x
expect "move by the client's title bar" "$((y + 80))" field "$id" rect.y
read -r x y w h <<<"$(rect "$id")"
drag $((x + w - 10)) $((y + h - 10)) $((x + w + 90)) $((y + h + 50))
expect "resize by the client's corner" "$((w + 100))" field "$id" rect.w
expect "resize by the client's corner" "$((h + 60))" field "$id" rect.h
pass "a window with its own frame is moved and resized by the client"

read -r x y w h <<<"$(rect "$id")"
move $((x + 10)) $((y + h - 10))
xdotool mousedown 1
wait_for "$out/probe.log" '^drag'
move 600 500
move 900 600
sleep 0.4
shot dragging
[[ $(pixel dragging 920 620) == 00FFFF* ]] || fail "no drag icon at the pointer"
xdotool mouseup 1
sleep 0.4
shot dropped
[[ $(pixel dropped 920 620) != 00FFFF* ]] || fail "the drag icon stayed after the drop"
pass "drag and drop shows its icon and removes it"
kill "$probe_pid"
wait_for "$log" 'window closed'

client "$probe" activate-unasked >"$out/unasked.log" 2>&1 &
probe_pid=$!
wait_for "$out/unasked.log" '^activation asked'
sleep 0.4
[[ $(field "$(id_of probe0)" focused) == true ]] || fail "a token from no input moved the focus"
kill "$probe_pid"
expect "windows gone" 0 stat_of windows
client "$probe" activate >"$out/activate.log" 2>&1 &
probe_pid=$!
wait_for "$out/activate.log" '^ready'
sleep 0.6
read -r x y w h <<<"$(rect "$(id_of probe0)")"
click $((x + w - 40)) $((y + h - 40))
wait_for "$out/activate.log" '^activation asked'
expect "activation after a click" true field "$(id_of probe1)" focused
pass "xdg-activation works from a click and not without one"
kill "$probe_pid"
expect "windows gone" 0 stat_of windows

client "$probe" idle 700 >"$out/idle.log" 2>&1 &
probe_pid=$!
wait_for "$out/idle.log" '^idled'
move 300 300
wait_for "$out/idle.log" '^resumed'
pass "idle notice and resume"
kill "$probe_pid"

client foot -o cursor.blink=no >"$out/foot-a.log" 2>&1 &
expect "one window" 1 stat_of windows
first=$(top_id)
client foot -o cursor.blink=no >"$out/foot-b.log" 2>&1 &
expect "two windows" 2 stat_of windows
second=$(top_id)
msg focus "$first" >/dev/null
msg action always-on-top >/dev/null
msg focus "$second" >/dev/null
expect "always on top stays above" "$first" top_id
[[ $(field "$first" above) == true && $(field "$second" focused) == true ]] || fail "wrong state"
msg focus "$first" >/dev/null
msg action always-on-top >/dev/null
msg focus "$second" >/dev/null
expect "and can be turned off" "$second" top_id
pass "always on top"
stop_comp

start_comp icon NEXUS_MOTION_SLOW=10
move 640 400
shot empty
open_foot 1
sleep 2
msg '{"cmd":"set-icon-rect","app_id":"foot","rect":{"x":20,"y":20,"w":40,"h":40}}' >/dev/null
msg minimize 1 >/dev/null
sleep 1.3
shot travelling
sleep 2
shot gone
moved=$(differ_in 260x200+0+0 travelling empty)
((moved > 500)) || fail "the window did not travel towards its icon ($moved pixels)"
left=$(differ_in 260x200+0+0 gone empty)
((left < 50)) || fail "something was left at the icon ($left pixels)"
pass "minimize travels to the task bar icon"
stop_comp

start_comp fades NEXUS_MOTION=fades NEXUS_MOTION_SLOW=10
open_foot 1
sleep 2
grep 'anim id=1 kind="open"' "$log" >"$out/anim.txt" || fail "no fade frames"
! grep -vq 'scale=1\(\.0\)\? ' "$out/anim.txt" || fail "reduced motion still scales: $(head -2 "$out/anim.txt")"
(($(grep -c . "$out/anim.txt") >= 3)) || fail "no fade"
pass "reduced motion fades without scaling"
stop_comp

start_comp bar
client "$bin/nexus-shell" >"$out/shell.log" 2>&1 &
shell_pid=$!
sleep 2.5
# The Terminal button of the task bar on a 1280x800 screen.
click 667 770
wait_for "$log" 'window opened id=1 '
expect "the terminal opens from the bar" foot field 1 app_id
sleep 1
shot running
click 667 770
expect "click minimizes the focused app" true field 1 minimized
click 667 770
expect "click restores it" false field 1 minimized
expect "and focuses it" true field 1 focused
pass "task bar launches, minimizes and restores"
kill "$shell_pid"
alive "after the shell left"
[[ $(field 1 minimized) == false ]] || fail "the window went with the shell"
stop_comp
pass "windows stay without the shell"
