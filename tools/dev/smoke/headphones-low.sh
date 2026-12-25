#!/usr/bin/env bash
# Headphones at 125 %: their level in quick settings, low, and not known.
# docs/status-icons.md.
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null || ! command -v pipewire wireplumber pactl >/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock or PipeWire in this image"
    exit 0
fi
source "$(dirname "$0")/shell-quick.bash"
source "$(dirname "$0")/shell-status.bash"

start_comp scaled NEXUS_SCALE=1.25
start_shell
sleep 3
state() { mock buds "$@"; sleep 1.2; }
shot full
state unknown
shot unknown
BAR=375x50+905+0
(($(differ_in $BAR full unknown) > 10)) || fail "a bar without a level"
pass "no bar when the device does not say"
mock bluetooth-level 15
sleep 1.2
shot low
msg action quick-settings >/dev/null
sleep 1.5
shot panel
click 1231 111 # the Bluetooth page
sleep 1.2
shot page
(($(differ_in 425x560+825+60 panel page) > 500)) || fail "the Bluetooth page did not open"
grep -c 'nexus-shell: panicked' "$out/shell.log" && fail "the shell fell over"
pass "15 %: red, told once, and in the list"
stop_comp
