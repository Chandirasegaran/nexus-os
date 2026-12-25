#!/usr/bin/env bash
# App limits: the notice before, the page over the app, "5 more minutes",
# "Not today", "Close", and never over a locked screen.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
data=$XDG_DATA_HOME/nexus/wellbeing.toml
printf '[appearance]\ndark = true\n[wellbeing]\non = true\n[wellbeing.limits]\nfoot = 10\n' >"$conf"

# foot has been used all but SECONDS of its 10 minutes today.
seed() {
    # What the window manager still holds is written first.
    sleep 3
    printf '[days."%s".apps]\nfoot = %s\n' "$(date +%F)" $((600 - $1)) >"$data"
    msg reload-config >/dev/null
}
typed() { sleep 0.3; wc -c <"$out/typed"; }

start_comp a NEXUS_LOCKER=/bin/false NEXUS_TEST_WELLBEING=120,2
start_shell NEXUS_DEBUG_LIMIT=1
open_foot 1 sh -c "cat >$out/typed"
msg focus 1 >/dev/null
sleep 1
shot free

seed 8
move 620 400
wait_for "$out/shell.log" 'limit page up'
sleep 1.5
shot page-dark
alive "with the page up"
[[ $(field 1 id) == 1 ]] || fail "the app was closed"
before=$(typed)
xdotool type abc
key Return
[[ $(typed) == "$before" ]] || fail "typing reached the app behind the page"
[[ $(grep -c 'limit page down' "$out/shell.log") == 0 ]] || fail "Enter pressed a button unasked"
pass "a notice, then the page over the app; typing does not reach it"

# "5 more minutes" by keyboard.
key Tab Return
wait_for "$out/shell.log" 'limit page down'
grep -q 'extra' "$data" || sleep 1
xdotool type def
key Return
grep -q def "$out/typed" || fail "the app does not get the keyboard back"
pass "5 more minutes: the app is back"

# The page again, in light, then "Not today".
printf '[appearance]\ndark = false\n[wellbeing]\non = true\n[wellbeing.limits]\nfoot = 10\n' >"$conf"
rm -f "$data"
seed 0
move 640 400
wait_for "$out/shell.log" 'limit page up' 2
sleep 1.5
shot page-light
key Tab Tab Return
wait_for "$out/shell.log" 'limit page down' 2
sleep 2
[[ $(grep -c 'limit page up' "$out/shell.log") == 2 ]] || fail "back after Not today"
pass "not today: it stays away"

# Never over the lock screen.
rm -f "$data"
seed 0
move 620 400
wait_for "$out/shell.log" 'limit page up' 3
msg action lock >/dev/null
expect "locked" true stat_of locked
wait_for "$out/shell.log" 'limit page down' 3
sleep 1
shot locked
pass "gone when the screen locks"
stop_comp

# "Close" asks the window to close.
start_comp b NEXUS_TEST_WELLBEING=120,2
start_shell NEXUS_DEBUG_LIMIT=1
ups=$(grep -c 'limit page up' "$out/shell.log")
open_foot 1
msg focus 1 >/dev/null
rm -f "$data"
seed 0
move 620 400
wait_for "$out/shell.log" 'limit page up' $((ups + 1))
sleep 1
key shift+Tab Return
expect "closed when asked" 0 nwin
pass "close: the window is asked to close"

# The page by the time Settings shows: the limit can be changed there.
seed 0
start --page wellbeing
value "the limit is shown" "10 min a day" limits
sleep 0.8
shot settings
quit
stop_comp
pass "done"
