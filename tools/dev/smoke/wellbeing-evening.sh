#!/usr/bin/env bash
# Evening: off at first; in its time the screens are warm (grey too if asked)
# and messages wait;
# and turning it off gives all back.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
printf '[appearance]\ndark = true\n' >"$conf"
start_comp a
start_shell
from=$(date -d '-1 hour' +%H:00)
to=$(date -d '+2 hour' +%H:00)
warm() { [[ $(stat_of night_light) -gt 0 ]]; }
# Whether the whole screen is shades of one tint: no hue of its own anywhere.
grey() {
    shot "$1"
    convert "$out/$1.png" -sample '64x40!' -depth 8 txt:- | python3 -c '
import re, sys
p = [tuple(map(int, re.findall(r"\d+", l.split("(")[1])[:3])) for l in sys.stdin if not l.startswith("#")]
k = [sum(c[i] for c in p) / max(sum(c[0] for c in p), 1) for i in (1, 2)]
print("yes" if all(abs(c[i + 1] - k[i] * c[0]) <= 4 for c in p for i in (0, 1)) else "no")'
}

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

start --page wellbeing
value "grey is off at first" off evening-grey
[[ $(grey colour) == no ]] || fail "grey before it was asked for"
at evening-grey
kept "grey turned on" true wellbeing evening_grey
expect "the screen is grey" yes grey settings-grey-light
sed -i 's/^dark = false/dark = true/' "$conf"
sleep 2
expect "and in dark" yes grey settings-grey-dark
warm || fail "grey took the night light away"
at evening-grey
kept "grey turned off" false wellbeing evening_grey
expect "the colours are back" no grey colour-back
at evening-grey
expect "grey again" yes grey grey-again
quit
pass "grey and warm, in light and dark, and back"

# The grey goes with the evening, though its own switch stays on.
printf '[appearance]\ndark = false\n[wellbeing]\nevening = false\nevening_grey = true\n' >"$conf"
for _ in $(seq 30); do warm || break; sleep 0.2; done
warm && fail "still warm after turning it off"
expect "no grey outside the evening" no grey off
pass "off gives the colours back"
stop_comp
pass "done"
