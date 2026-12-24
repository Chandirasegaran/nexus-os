#!/usr/bin/env bash
# Idle: the screen dims, then locks; any input takes the shade away.
source "$(dirname "$0")/lib.sh"
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[power]\ndim_after_s = 3\nlock_after_s = 4\nscreen_off_after_s = 0\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
brightness() { convert "$out/$1.png" -colorspace Gray -format '%[fx:int(mean*1000)]' info:; }

start_comp "" NEXUS_LOCKER=/bin/false NEXUS_XWAYLAND=0
open_foot 1 -o colors.background=ffffff --maximized
move 640 400
shot lit
sleep 4
shot dimmed
(($(brightness dimmed) * 10 < $(brightness lit) * 7)) || fail "not dimmed: $(brightness lit) then $(brightness dimmed)"
expect "not locked yet" false stat_of locked
move 600 300
sleep 0.5
shot again
(($(brightness again) * 10 > $(brightness lit) * 9)) || fail "still dimmed after moving the pointer"
pass "dims after the idle time and lights up on input"
for _ in $(seq 100); do [[ $(stat_of locked) == true ]] && break; sleep 0.1; done
expect "locks some seconds after dimming" true stat_of locked
pass "locks after the dimming"
stop_comp
