#!/usr/bin/env bash
# A window that draws its own frame, as browsers do: it is resized from just
# outside its border, where its shadow hangs, and its menus end above the task
# bar.
source "$(dirname "$0")/lib.sh"
probe="$bin/examples/probe"

start_comp
start_shell
client "$probe" shadow >"$out/probe.log" 2>&1 &
probe_pid=$!
wait_for "$log" 'window opened id=1 '
sleep 1
expect "its own frame" false field 1 decorated
read -r x y w h <<<"$(rect 1)"
shot window

# The last pixels inside the border stay the program's own.
click $((x + w - 2)) $((y + h / 2))
wait_for "$out/probe.log" "^press 0 $((w - 2)) "
[[ $(rect 1) == "$x $y $w $h" ]] || fail "a press inside changed the window: $(rect 1)"

# From just outside the right border.
drag $((x + w + 5)) $((y + h / 2)) $((x + w + 85)) $((y + h / 2)) resizing
expect "resize from outside the border" "$x $y $((w + 80)) $h" rect 1
read -r x y w h <<<"$(rect 1)"
# From outside the top left corner: the other two sides stay where they are.
drag $((x - 5)) $((y - 5)) $((x - 45)) $((y - 35))
expect "resize from outside a corner" "$((x - 40)) $((y - 30)) $((w + 40)) $((h + 30))" rect 1
read -r x y w h <<<"$(rect 1)"
drag $((x + w + 5)) $((y + h + 5)) $((x + w - 35)) $((y + h - 25))
expect "and from the opposite one" "$x $y $((w - 40)) $((h - 30))" rect 1
shot resized
pass "a window with its own frame is resized from outside its border and corners"

# A menu that would fit on the screen, but not above the task bar.
bottom=$(msg outputs | python3 -c 'import json,sys
r = json.load(sys.stdin)["outputs"][0]["work_area"]; print(r["y"] + r["h"])')
((bottom < 780)) || fail "no task bar: the work area ends at $bottom"
# The menu is 300 high: from here its end would be half way down the bar.
at=$((bottom - 300 + (800 - bottom) / 2))
read -r x y w h <<<"$(rect 1)"
drag $((x + 100)) $((y + 10)) $((x + 100)) $((at - 100 + 10))
expect "moved down" "$((at - 100))" field 1 rect.y
read -r x y w h <<<"$(rect 1)"
move $((x + 40)) "$at"
xdotool click 3
wait_for "$out/probe.log" '^menu '
sleep 0.5
shot menu
read -r _ mx my mw mh <<<"$(grep '^menu ' "$out/probe.log" | tail -n 1)"
top=$((y + my))
((top + mh <= bottom)) || fail "the menu ends at $((top + mh)), behind the task bar at $bottom"
((mh == 300)) || fail "the menu was made smaller: $mh"
see $((x + mx + mw / 2)) $((top + mh - 5)) 00C000 "the lower end of the menu"
pass "a menu near the task bar ends above it"
kill "$probe_pid"
expect "windows gone" 0 stat_of windows

client "$probe" fixed >"$out/fixed.log" 2>&1 &
probe_pid=$!
wait_for "$log" 'window opened id=2 '
sleep 1
read -r x y w h <<<"$(rect 2)"
drag $((x + w + 5)) $((y + h + 5)) $((x + w + 85)) $((y + h + 55))
[[ $(rect 2) == "$x $y $w $h" ]] || fail "a window of one size was resized: $(rect 2)"
pass "a window of one size is left as it is"
kill "$probe_pid"
alive "at the end"
stop_comp
