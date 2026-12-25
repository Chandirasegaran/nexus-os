#!/usr/bin/env bash
# Evening: off at first; in its time the screens are warm and messages wait;
# and turning it off gives all back.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
printf '[appearance]\ndark = true\n' >"$conf"
start_comp a
start_shell
from=$(date -d '-1 hour' +%H:00)
to=$(date -d '+2 hour' +%H:00)
warm() { [[ $(stat_of night_light) -gt 0 ]]; }

start --page wellbeing
value "off at first" off evening
is "no times while off" false '"evening-from" in r'
sleep 0.5
warm && fail "warm while off"
at evening
kept "turned on" true wellbeing evening
is "the times are offered" true '"evening-from" in r and "evening-to" in r'
sleep 0.8
shot settings-dark
quit
pass "off at first, then on"

printf '[appearance]\ndark = false\n[wellbeing]\nevening = true\nevening_from = "%s"\nevening_to = "%s"\n' "$from" "$to" >"$conf"
sleep 2
expect "warm in the evening" yes sh -c "[ $(stat_of night_light) -gt 0 ] && echo yes"
dbus-send --session --print-reply --type=method_call --dest=org.freedesktop.Notifications \
    /org/freedesktop/Notifications org.freedesktop.Notifications.Notify \
    string:Chatter uint32:0 string: string:"In the evening" string:body \
    array:string: dict:string:variant: int32:4000 >/dev/null
sleep 1.5
shot evening-light
start --page wellbeing
sleep 0.8
shot settings-light
quit
pass "warm, and messages wait"

printf '[appearance]\ndark = false\n[wellbeing]\nevening = false\n' >"$conf"
for _ in $(seq 30); do warm || break; sleep 0.2; done
warm && fail "still warm after turning it off"
pass "off gives the colours back"
stop_comp
pass "done"
