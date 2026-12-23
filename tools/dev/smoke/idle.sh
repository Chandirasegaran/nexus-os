#!/usr/bin/env bash
# Nothing moves, nothing is drawn. Task bar layout and memory.
source "$(dirname "$0")/lib.sh"

mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
start_comp
start_shell
move 640 400
shot bar
[[ $(pixel bar 2 797) == 153A30* && $(pixel bar 1277 742) == 153A30* ]] || fail "no bar at the bottom"
[[ $(pixel bar 640 737) != 153A30* ]] || fail "bar is taller than 60 px"
pass "task bar shows at the bottom"

open_foot 1
key super+Up
expect "maximize" maximized field 1 state
expect "maximized height" 700 field 1 rect.h
sleep 1
shot maximized
covered=$(differ_in 300x60+0+740 bar maximized)
((covered == 0)) || fail "maximized window covers the task bar"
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
