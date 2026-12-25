#!/usr/bin/env bash
# Settings: home, categories and pages by keyboard and mouse; every control
# changes the real setting; a change made elsewhere shows; search finds rows;
# the previews follow; the narrow window works; and it idles.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
printf '[appearance]\ndark = true\n' >"$conf"
start_comp a
start

read -r ms mb < <(dbg stats | python3 -c 'import json,sys;s=json.load(sys.stdin);print(s["first_draw_ms"],s["pss_kb"]//1024)')
echo "   first frame after $ms ms, PSS $mb MB"
awk -v ms="$ms" 'BEGIN { exit !(ms < 400) }' || fail "first frame took $ms ms"
((mb < 100)) || fail "$mb MB"
expect "app id" org.nexusos.Settings field 1 app_id
is "opens on Home" home 'a["page"]'
is "the computer at the top" Computer 'a["head"]'
is "used most: a start set" true '"page:background" in r and "page:display" in r'
is "no tile without its service" false 'any(i.startswith("tile:") for i in r)'
shot home-dark

# Category, row, back: by keyboard.
key ctrl+Next
is "the next category" system 'a["page"]'
is "on the side bar" system 'a["side"]'
is "large rows with their values" true 'all(i.startswith("page:") for i in r) and "page:shortcuts" in r'
key Tab Down
is "on a row" page:sound 'a["focus"]'
key Return
is "opens its page" sound 'a["page"]'
key alt+Left
is "Alt+Left goes back" system 'a["page"]'
is "to the row it came from" page:sound 'a["focus"]'
key Return
key BackSpace
is "Backspace too" system 'a["page"]'
key BackSpace
is "and on to Home" home 'a["page"]'
# By mouse: a row, the path, the back button.
key ctrl+Next
at page:display
is "a click opens the page" display 'a["page"]'
read -r x y < <(st "'%d %d' % tuple(a['path'])")
click_in "$x" "$y"
is "the path goes back" system 'a["page"]'
at page:windows
is "windows page" windows 'a["page"]'
xdotool click 8
sleep 0.3
is "the mouse's back button" system 'a["page"]'
pass "category, row and back, by keyboard and mouse"

# Arriving moves once; then nothing is drawn.
sleep 1.5
is "at rest" false 'a["animating"]'
before=$(stat_of frames)
at page:notifications
sleep 1
moved=$(($(stat_of frames) - before))
((moved >= 4)) || fail "the page did not move: $moved frames"
is "and at rest again" false 'a["animating"]'
pass "page and pictures move once ($moved frames)"

# Shortcuts: the real list, and what is typed filters it.
go shortcuts shortcut-search
is "lists them" true 'len(a["rows"]) > 30'
key Return
xdotool type --delay 20 "lock the"
is "filtered" "Win + L" '[x["value"] for x in a["rows"] if x["name"] == "Lock the screen"][0]'
is "to what matches" "['key:lock']" '[x for x in r if x.startswith("key:")]'
key Tab
key alt+Left
pass "keyboard shortcuts: listed and searched"

go colours theme
key Right
kept "Light by the arrow keys" false appearance dark
value "the row follows" Light theme
is "the preview is light" false 'a["dark"]'
is "the look is at the top" Look 'a["head"]'
sleep 0.5
shot colours-light
key Left
kept "Dark again" true appearance dark
go background wallpaper
key Right
is "the preview shows the new wallpaper" Delta 'a["preview"]'
kept "and it is set" delta wallpaper picture
key Left
is "and back" Confluence 'a["preview"]'
go taskbar taskbar-hide
key space
kept "hide the task bar" true taskbar auto_hide
# A change made elsewhere shows at once.
sed -i 's/auto_hide = true/auto_hide = false/' "$conf"
value "a change made elsewhere" off taskbar-hide
pass "Personalize: theme, wallpaper with preview, task bar; changes from outside show"

go windows snap
key space
kept "snapping off" false windows snap
go windows join
key space
kept "new workspaces are joined" true windows join
key space
kept "new workspaces are not joined" false windows join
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
is "next category by keys" devices 'a["page"]'
is "on the side bar" devices 'a["side"]'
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
is "--row finds its page" colours 'a["page"]'
is "and sits on the row" accent 'a["focus"]'

quit

# A narrow window: the side bar is icons, search moves to the title line.
printf '{"width":540,"height":600}' >"$XDG_DATA_HOME/nexus/settings-window.json"
start --page system
is "narrow" true 'a["narrow"]'
shot narrow
key ctrl+f
xdotool type --delay 20 night
is "search works there" true '"go:display:night-light" in r'
key Return
is "and opens" display 'a["page"]'
key alt+Left
is "back" system 'a["page"]'
quit
rm "$XDG_DATA_HOME/nexus/settings-window.json"
pass "narrow window"

# With reduce motion nothing moves.
printf '[appearance]\ndark = true\nreduce_motion = true\n' >"$conf"
start --page system
at page:sound
is "no motion" false 'a["animating"]'
is "page changed" sound 'a["page"]'
pass "reduce motion"

! grep -q panicked "$out/settings.log" || fail "a panic was logged"
quit
stop_comp
