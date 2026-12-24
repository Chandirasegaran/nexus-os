#!/usr/bin/env bash
# The mouse lies still while windows open and close under it: the one below it
# knows, and a click without a move arrives.
source "$(dirname "$0")/lib.sh"

start_comp "" NEXUS_XWAYLAND=0
export WAYLAND_DEBUG=1
move 640 400
heard() { # ID EVENT: how often a client got a pointer event
    grep -cE "wl_pointer[#@][0-9]+\.$2\(" "$out/foot$1.log" || true
}

open_foot 1
expect "the first window knows the mouse" 1 heard 1 enter
xdotool click 1
expect "a click without a move arrives" 2 heard 1 button

open_foot 2
second=$foot_pid
expect "the second window opens under it" 1 heard 2 enter
expect "the first one is told" 1 heard 1 leave
xdotool click 1
expect "the click goes to the upper one" 2 heard 2 button
expect "not to the lower one" 2 heard 1 button

kill "$second"
expect "the lower one has the mouse again" 2 heard 1 enter
xdotool click 1
expect "and gets the click" 4 heard 1 button

sleep 1
frames=$(stat_of frames)
sleep 2
(($(stat_of frames) - frames <= 1)) || fail "a still mouse draws frames"
pass "windows that open and close under a still mouse get its clicks"
stop_comp
