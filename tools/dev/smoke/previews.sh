#!/usr/bin/env bash
# Resting the pointer on an open app in the task bar shows its windows, small
# and live; a click brings one up and the cross closes it.
source "$(dirname "$0")/lib.sh"

start_comp
start_shell
open_foot 1
open_foot 2
move 640 300
sleep 1
shot before
move 718 770
sleep 1.5
shot hover
(($(differ_in 424x174+428+558 before hover) > 20000)) || fail "no preview on hover"
pass "a preview appears on hover"
# Click the first picture: that window comes forward.
click 535 660
expect "a click brings the window up" true field 1 focused
move 640 300
sleep 1
move 718 770
sleep 1.2
# The cross of the first card closes it.
click 698 585
expect "one window left" 1 sh -c "'$bin/nexus-msg' windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)[\"windows\"]))'"
sleep 0.6
shot one
pass "a click brings the window up, the cross closes it"
move 640 300
sleep 1
shot gone
(($(differ_in 424x60+428+560 gone before) < 3000)) || fail "the preview stayed"
kill -0 "$shell_pid" || fail "the shell died"
stop_comp
