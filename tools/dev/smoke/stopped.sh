#!/usr/bin/env bash
# A stopped program (the memory watcher or the Task manager's "Pause") reads
# nothing. The pointer, the wheel and the keys must not pile up for it, or the
# window manager's connection to it is closed and it can never be used again.
source "$(dirname "$0")/lib.sh"
start_comp "" NEXUS_XWAYLAND=0

open_foot 1
# Stopped in the middle of a drag, which holds the pointer on the window.
move 500 300
xdotool mousedown 1
sleep 0.2
kill -STOP "$foot_pid"
# Thousands of real motions, not merged into a few by the X server.
for _ in $(seq 4); do
    for x in $(seq 350 3 900); do echo "mousemove $x 300 sleep 0.001"; done | xdotool -
done
xdotool mouseup 1
for _ in $(seq 4); do
    for x in $(seq 350 3 900); do echo "mousemove $x 320 sleep 0.001"; done | xdotool -
done
for _ in $(seq 400); do echo "click 5 sleep 0.002"; done | xdotool -
xdotool type --delay 2 "$(printf 'lost %.0s' {1..80})"
alive "while a stopped program was used"
kill -CONT "$foot_pid"
sleep 1

# It goes on, and can be used: what was typed while it stood is not in it.
click 600 400
text_in "echo ok > $out/typed"
xdotool key Return
for _ in $(seq 50); do [[ -e $out/typed ]] && break; sleep 0.1; done
[[ $(cat "$out/typed" 2>/dev/null) == ok ]] || fail "after going on, the program cannot be typed into"
kill -0 "$foot_pid" || fail "the program is gone"
stop_comp
pass "a stopped program goes on and can be used"
