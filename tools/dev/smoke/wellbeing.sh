#!/usr/bin/env bash
# Digital wellbeing: off at first; the window manager counts the focused app
# only while on, not while idle; the page shows it and deletes it.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
printf '[appearance]\ndark = true\n' >"$conf"
data=$XDG_DATA_HOME/nexus/wellbeing.toml
# Idle after 4 s and a write every 2 s, in place of 2 minutes and 1 minute.
start_comp a NEXUS_TEST_WELLBEING=4,2

# SECONDS of an app today, `total` for all, `unlocks` for unlocks.
counted() {
    python3 -c 'import sys,tomllib,os
p=sys.argv[1]
d=tomllib.load(open(p,"rb")).get("days",{}) if os.path.exists(p) else {}
w=sys.argv[2]
if w=="unlocks": print(sum(v.get("unlocks",0) for v in d.values()))
elif w=="total": print(sum(sum(v.get("hours",[])) for v in d.values()))
else: print(sum(v.get("apps",{}).get(w,0) for v in d.values()))' "$data" "$1"
}
stir() { xdotool mousemove $((600 + RANDOM % 80)) 400; }
use() { for _ in $(seq "$1"); do stir; sleep 1; done; }

open_foot 1
use 4
[[ ! -e $data ]] || fail "counted while off"
pass "off at first: nothing is kept"

start --page wellbeing
is "the page" wellbeing 'a["page"]'
value "the switch is off" off wellbeing-on
is "no history or limits yet" true 'list(r) == ["wellbeing-on", "break-eyes", "break-stand", "evening"]'
sleep 0.8
shot off-dark
at wellbeing-on
kept "turned on" true wellbeing on
value "the switch says so" on wellbeing-on
quit

msg focus 1 >/dev/null
use 7
(($(counted foot) >= 4)) || fail "foot has $(counted foot) s"
# Read once: a write may land between two reads.
cp "$data" "$out/once.toml"
python3 -c 'import sys,tomllib
for d in tomllib.load(open(sys.argv[1],"rb"))["days"].values():
    sys.exit(sum(d["hours"]) < sum(d["apps"].values()))' "$out/once.toml" || fail "total under the apps"
[[ $(stat -c %a "$data") == 600 ]] || fail "mode $(stat -c %a "$data")"
! grep -qiE 'title|http|/' "$data" || fail "more than names and times is kept"
pass "counted, in a file only the person can read"

sleep 8
before=$(counted total)
written=$(stat -c %y "$data")
sleep 6
[[ $(counted total) == "$before" ]] || fail "counted while idle"
[[ $(stat -c %y "$data") == "$written" ]] || fail "written while idle"
pass "nothing is counted or written while idle"

use 3
(($(counted total) > before)) || fail "did not start again after idle"

start --page wellbeing
is "time today" true 'r["today-time"]["value"] != "0 min"'
is "the app by name" true 'any(v["name"].lower().startswith("foot") for k,v in r.items() if k.startswith("today-app"))'
is "the week" true '"week-days" in r and len(r["week-days"]["value"].split()) == 7'
sleep 0.8
shot today-dark
go wellbeing wellbeing-delete
sleep 0.8
shot week-dark
go wellbeing wellbeing-on
printf '[appearance]\ndark = false\n[wellbeing]\non = true\n' >"$conf"
sleep 1.5
shot today-light
go wellbeing wellbeing-delete
sleep 0.8
shot week-light
at wellbeing-delete
sleep 0.5
[[ $(counted total) -le 3 ]] || fail "not deleted: $(counted total) s left"
pass "today, the week and delete all"
quit
sleep 3
(($(counted total) <= 12)) || fail "deleted time came back"

stop_comp
pass "done"
