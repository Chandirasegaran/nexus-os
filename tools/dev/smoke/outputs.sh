#!/usr/bin/env bash
# Two outputs, and fractional scaling.
source "$(dirname "$0")/lib.sh"

outputs() { msg outputs | python3 -c 'import json,sys; print(*[(o["name"],o["rect"]["x"],o["rect"]["w"],o["scale"]) for o in json.load(sys.stdin)["outputs"]])'; }

start_comp two NEXUS_OUTPUTS=2
[[ $(outputs) == "('winit', 0, 640, 1.0) ('winit-2', 640, 640, 1.0)" ]] || fail "outputs: $(outputs)"
move 300 400
open_foot 1 -W 40x10
expect "on the first output" winit field 1 output
key super+shift+Right
expect "Win+Shift+Right" winit-2 field 1 output
key super+Up
expect "maximize on the second output" "640 0 640 800" rect 1
sleep 0.6
shot two
key super+shift+Left
expect "Win+Shift+Left" "0 0 640 800" rect 1
pass "windows move between two outputs and maximize on each"
stop_comp

start_comp scaled NEXUS_SCALE=1.25
[[ $(outputs) == "('winit', 0, 1024, 1.25)" ]] || fail "scale: $(outputs)"
open_foot 1
key super+Up
expect "logical size at 125%" "0 0 1024 640" rect 1
sleep 0.8
shot scaled
pass "fractional scale 1.25"
stop_comp
