#!/usr/bin/env bash
# Break reminders: after some use, not while off, not into full screen, and
# nothing kept when only reminders are on.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
printf '[appearance]\ndark = true\n' >"$conf"
# Idle after 30 s; look away after 5 s of use, stand up after 14.
start_comp a NEXUS_TEST_WELLBEING=30,2,5,14
start_shell NEXUS_DEBUG_FRAMES=1
toasts() { msg stats >/dev/null; grep -c 'window opened\|nexus-toasts' "$log" || true; }
use() { for _ in $(seq "$1"); do xdotool mousemove $((600 + RANDOM % 80)) 400; sleep 1; done; }

start --page wellbeing
is "both off at first" true 'r["break-eyes"]["value"] == "off" and r["break-stand"]["value"] == "off"'
quit
# What the shell shows is told apart by the picture of the corner.
corner() { shot "$1"; }
use 7
corner before
at_corner() { differ_in 360x120+920+620 before "$1"; }
corner still
(($(at_corner still) < 500)) || fail "a reminder while off"

printf '[appearance]\ndark = true\n[wellbeing]\nbreak_eyes = true\nbreak_stand = true\n' >"$conf"
msg reload-config >/dev/null
use 7
corner eyes-dark
(($(at_corner eyes-dark) > 2000)) || fail "no reminder to look away"
pass "look away"
use 9
corner stand-dark
[[ ! -e $XDG_DATA_HOME/nexus/wellbeing.toml ]] || fail "kept while counting is off"
pass "stand up, and nothing is kept"

# A full-screen window is not interrupted.
sleep 25
open_foot 1 --fullscreen
sleep 1
shot plain
use 9
shot fullscreen
(($(differ_in 360x120+920+620 plain fullscreen) < 500)) || fail "a reminder over full screen"
pass "not into full screen"
printf '[appearance]\ndark = false\n[wellbeing]\nbreak_eyes = true\n' >"$conf"
msg reload-config >/dev/null
sleep 1
start --page wellbeing
is "the switches" true 'r["break-eyes"]["value"] == "on" and r["break-stand"]["value"] == "off"'
sleep 0.8
shot settings-light
use 7
shot eyes-light
quit
stop_comp
pass "done"
