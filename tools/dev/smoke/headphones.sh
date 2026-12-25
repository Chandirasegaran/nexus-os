#!/usr/bin/env bash
# Headphones, earbuds and speakers with their battery as a bar below the sign.
# docs/status-icons.md.
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null || ! command -v pipewire wireplumber pactl >/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock or PipeWire in this image"
    exit 0
fi
source "$(dirname "$0")/shell-quick.bash"
source "$(dirname "$0")/shell-status.bash"

start_comp
start_shell
move 640 400
sleep 3
BAR=300x40+980+0
state() { mock buds "$@"; sleep 1.2; }
shot full
state 45
shot half
(($(differ_in $BAR full half) > 3)) || fail "the bar did not follow the level"
pass "the bar follows the level"
state 70 audio-card
shot speaker
(($(differ_in $BAR full speaker) > 10)) || fail "a speaker looks like headphones"
pass "a speaker has its own sign"
state 70 audio-headset
n=$(idle_frames 3)
((n == 0)) || fail "$n frames while nothing changed"
pass "0 frames in 3 s"
state gone
shot gone
(($(differ_in $BAR full gone) > 10)) || fail "the sign stayed after the headphones left"
mock usb-headset 60
sleep 1.5
shot usb
(($(differ_in $BAR gone usb) > 10)) || fail "a USB headset is not shown"
pass "it leaves with the headphones; a USB headset shows too, charging"
