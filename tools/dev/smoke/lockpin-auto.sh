#!/usr/bin/env bash
# The PIN opens the lock screen with its last character.
# accounts
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/lockpin.bash"

start_comp "" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
lock
keys 246
expect "a shorter one waits" true stat_of locked
keys 8
expect "the last character opens it" false stat_of locked
lock
keys 1111
expect "a wrong one of full length" true stat_of locked
sleep 2 # PAM is slow to say no, and keys are dropped until it does.
keys $pin
expect "and the right one after it" false stat_of locked
# Typed past the end: the window under the lock gets none of it.
open_foot 1 sh -c "stty -echo -icanon; exec cat >'$out/typed'"
sleep 1
lock
xdotool type --delay 100 ${pin}97531
sleep 2
expect "it opened" false stat_of locked
[[ ! -s $out/typed ]] || fail "keys reached the window: $(cat "$out/typed")"
xdotool type after
sleep 0.5
[[ $(cat "$out/typed") == after ]] || fail "the window has no keyboard: $(cat "$out/typed")"
kill "$foot_pid"
# Four wrong of full length, then the right one: five tries in all would be off.
lock
for _ in 1 2 3 4; do keys 1111; sleep 4; done # past the growing wait
sleep 12
keys $pin
expect "a wrong one costs one try, not more" false stat_of locked
pass "the PIN opens without Enter, once, and nothing typed after it gets through"

stop_comp
kill "$authd"
