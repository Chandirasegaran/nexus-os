#!/usr/bin/env bash
# Nothing moves, nothing is drawn. Task bar layout and memory.
source "$(dirname "$0")/lib.sh"

start_comp
client "$bin/nexus-shell" >"$out/shell.log" 2>&1 &
shell_pid=$!
sleep 2.5
kill -0 "$shell_pid" || fail "nexus-shell exited"
move 640 400
shot bar
[[ $(pixel bar 2 797) == 153A30* && $(pixel bar 1277 742) == 153A30* ]] || fail "no bar at the bottom"
[[ $(pixel bar 2 737) == 417A68* ]] || fail "bar is taller than 60 px"
pass "task bar shows at the bottom"

open_foot 1
key super+Up
expect "maximize" maximized field 1 state
expect "maximized height" 740 field 1 rect.h
sleep 1
shot maximized
(($(compare -metric AE <(convert "$out/bar.png" -crop 300x60+0+740 png:-) \
    <(convert "$out/maximized.png" -crop 300x60+0+740 png:-) null: 2>&1 | awk '{printf "%d",$1}') == 0)) ||
    fail "maximized window covers the task bar"
pass "maximized window stops above the task bar"

echo "   PSS nexus-comp:  $(pss "$comp_pid") MB (GL via llvmpipe, Xwayland not counted)"
echo "   PSS nexus-shell: $(pss "$shell_pid") MB (tiny-skia)"
xw=$(pgrep -P "$comp_pid" Xwayland || true)
[[ -z $xw ]] || echo "   PSS Xwayland:    $(pss "$xw") MB"

sleep 2
before=$(stat_of frames)
ticks() { awk '{print $14 + $15}' "/proc/$comp_pid/stat"; }
cpu0=$(ticks)
sleep 5
cpu1=$(ticks)
frames=$(($(stat_of frames) - before))
echo "   rendered frames over 5 s idle: $frames; compositor CPU ticks: $((cpu1 - cpu0)) (of 100/s)"
# The task bar clock may tick once.
((frames <= 1)) || fail "compositor redraws while idle"
pass "idle"
stop_comp
