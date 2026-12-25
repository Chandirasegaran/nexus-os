#!/usr/bin/env bash
# Focus: its tile and page, do not disturb and held messages while it runs,
# the clock in the top bar, and the end by itself.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
printf '[appearance]\ndark = true\n[quick_settings]\ntiles = [{ name = "focus", wide = true }, { name = "dnd", wide = true }]\n' >"$conf"
start_comp a
start_shell
notify() {
    dbus-send --session --print-reply --type=method_call --dest=org.freedesktop.Notifications \
        /org/freedesktop/Notifications org.freedesktop.Notifications.Notify \
        string:"$1" uint32:0 string: string:"$2" string:body \
        array:string: dict:string:variant: int32:4000 >/dev/null
}
toasts() { grep -c 'nexus-toasts' "$log" || true; }
until_of() { saved wellbeing focus_until 2>/dev/null || echo 0; }

notify Chatter "Before"
sleep 1
# Open quick settings, the tile by keyboard: Enter on "Focus".
msg action quick-settings >/dev/null
sleep 1
key Tab Return
sleep 1
shot page-dark
pass "the tile opens the choice"
# "25 minutes" and "End focus", by mouse.
click 964 158
left=$(($(until_of) - $(date +%s)))
((left > 1490 && left <= 1500)) || fail "25 minutes gave $left s"
sleep 0.8
shot started
click 1210 127
expect "ended on the page" 0 until_of
sleep 0.5
pass "25 minutes and End focus"

# Hold back Chatter's messages, then 25 minutes, written as the page does.
msg action quick-settings >/dev/null
sleep 0.5
now=$(date +%s)
printf '[wellbeing]\nfocus_until = %s\nfocus_hide = ["Chatter"]\n' $((now + 1500)) >>"$conf"
sleep 1.5
shot bar-dark
msg action quick-settings >/dev/null
sleep 1
shot tile-on
key Tab shift+Return
sleep 1
shot running
msg action quick-settings >/dev/null
sleep 1

before=$(stat_of frames)
notify Chatter "Held back"
notify Other "Waits quietly"
sleep 1.5
shot quiet
msg action notifications >/dev/null
sleep 1
shot list-during
msg action notifications >/dev/null
sleep 0.5
pass "messages wait while focus runs"

# Ended from the tile: what was held is in the list.
msg action quick-settings >/dev/null
sleep 1
key Tab Return
expect "ended by the tile" 0 until_of
msg action quick-settings >/dev/null
sleep 0.5
msg action notifications >/dev/null
sleep 1
shot list-after
msg action notifications >/dev/null
sleep 0.5

# It ends by itself.
python3 - "$conf" $(($(date +%s) + 4)) <<'PY'
import re, sys
p, until = sys.argv[1], sys.argv[2]
s = open(p).read()
s = re.sub(r"focus_until = \d+", f"focus_until = {until}", s)
s = s.replace("dark = true", "dark = false")
open(p, "w").write(s)
PY
sleep 1.5
shot bar-light
msg action quick-settings >/dev/null
sleep 1
key Tab shift+Return
sleep 1
shot running-light
msg action quick-settings >/dev/null
expect "ends by itself" 0 until_of
sleep 1
msg action quick-settings >/dev/null
sleep 1
key Tab Return
sleep 1
shot page-light
pass "ends from the tile and by itself"
stop_comp
pass "done"
