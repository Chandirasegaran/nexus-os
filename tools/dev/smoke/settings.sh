#!/usr/bin/env bash
# Settings: every control here changes the real setting, a change made
# elsewhere shows, search finds rows, the keyboard reaches them, and it idles.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
printf '[appearance]\ndark = true\n' >"$conf"
start_comp a
start

read -r ms mb < <(dbg stats | python3 -c 'import json,sys;s=json.load(sys.stdin);print(s["first_draw_ms"],s["pss_kb"]//1024)')
echo "   first frame after $ms ms, PSS $mb MB"
awk -v ms="$ms" 'BEGIN { exit !(ms < 400) }' || fail "first frame took $ms ms"
((mb < 90)) || fail "$mb MB"
expect "app id" org.nexusos.Settings field 1 app_id
is "opens on Personalize" personalize 'a["page"]'

go personalize theme
key Right
kept "Light by the arrow keys" false appearance dark
value "the row follows" Light theme
shot personalize-light
key Left
kept "Dark again" true appearance dark
go personalize taskbar-hide
key space
kept "hide the task bar" true taskbar auto_hide
# A change made elsewhere shows at once.
sed -i 's/auto_hide = true/auto_hide = false/' "$conf"
value "a change made elsewhere" off taskbar-hide
pass "Personalize: theme, task bar; changes from outside show"

go windows snap
key space
kept "snapping off" false windows snap
go windows gap
key Right
kept "a wider gap" 16 windows gap
go windows corner-top-right
key Return
sleep 0.3
key Down Down Return
kept "a hot corner" start hot_corners top_right
! grep -qE 'unknown field|using defaults' "$log" || fail "the compositor did not take the settings"
pass "Windows: snapping, gaps and a hot corner, taken by the compositor"

go notifications dnd
key space
kept "Do not disturb" true notifications do_not_disturb
key space
go notifications dnd-schedule
key space
kept "scheduled" true notifications scheduled
is "its times appear" true '"dnd-from" in r'
pass "Notifications: do not disturb and its schedule"

go display night-light
key space
kept "night light on" true night_light on
key space
kept "and off" false night_light on
# A nested window has one size, so the screen itself stays as it is; what
# counts here is the question, going back, and what is remembered.
remembered() { grep -rls '"scale": 1.25' "$XDG_STATE_HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" 2>/dev/null | wc -l; }
ask_scale() {
    go display scale
    key Return
    sleep 0.3
    key Down Return
    is "asks to keep the new screen" keep 'a["sheet"]["kind"]'
}
ask_scale
key Escape
is "Escape goes back" "" 'a["sheet"]'
expect "nothing remembered" 0 remembered
ask_scale
sleep 16
is "left alone it goes back" "" 'a["sheet"]'
expect "still nothing remembered" 0 remembered
ask_scale
key k
expect "kept is remembered" 1 remembered
pass "Display: night light; a new scale is asked about, and remembered only if kept"

# Search: by other words too, and Enter goes to the row.
key ctrl+f
xdotool type --delay 20 volume
is "search finds volume" true '"go:sound:volume" in r'
key Return
is "goes to the page" sound 'a["page"]'
key ctrl+f
xdotool type --delay 20 zzqq
is "nothing found" 0 'len(a["rows"])'
key Escape
is "Escape clears" "" 'a["query"]'
# The keyboard: side bar, then into the rows.
key ctrl+Next
is "next page by keys" notifications 'a["page"]'
is "on the side bar" notifications 'a["side"]'
key Tab
is "Tab into the rows" true 'a["focus"] is not None'
pass "search and keyboard"

sleep 2
before=$(stat_of frames)
sleep 4
n=$(($(stat_of frames) - before))
((n <= 2)) || fail "$n frames in 4 s while idle"
pass "idle: $n frames in 4 s"

# `--row` alone finds its page on a fresh start.
quit
start --row accent
is "--row finds its page" personalize 'a["page"]'
is "and sits on the row" accent 'a["focus"]'

! grep -q panicked "$out/settings.log" || fail "a panic was logged"
quit
stop_comp
