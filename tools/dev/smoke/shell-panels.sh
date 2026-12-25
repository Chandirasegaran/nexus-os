#!/usr/bin/env bash
# The task bar, Start, search, run, the power menu and a panel that breaks.
source "$(dirname "$0")/lib.sh"
PANEL=FBFCFA
mkdir -p "$HOME/Documents"
echo hi >"$HOME/Documents/report-final.txt"

mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
start_comp
start_shell NEXUS_SHELL_PANIC=run
# Bottom bar, 1280 wide with two installed pins: Start, search, foot, Firefox.
see 2 797 153A30 "task bar"
see 2 20 153A30 "top bar"

click 513 770
see 700 600 $PANEL "Start opens from its button"
shot start
text_in foot
shot start-search
key Return
wait_for "$log" 'window opened id=1 '
pass "Start finds an app as you type and opens it"
sleep 0.8

click 718 770
expect "task button minimizes" true field 1 minimized
click 718 770
expect "and brings it back" false field 1 minimized
key super+1
expect "Win+1 is the first task" true field 1 minimized
key super+1
expect "Win+1 again" false field 1 minimized
pass "task button and Win+1"

move 718 770
xdotool click 3
sleep 0.8
shot task-menu
key Escape
move 718 770
sleep 1.2
shot preview
move 640 300
sleep 1
pass "menu and preview drawn"

click 513 770
see 700 600 $PANEL "Start"
key Escape
gone 700 600 $PANEL "Escape closes Start"
click 513 770
see 700 600 $PANEL "Start"
click 100 400
gone 700 600 $PANEL "a click outside closes Start"
pass "Start closes"

msg action search >/dev/null
sleep 0.8
text_in report
shot search-file
key Return
wait_for "$out/opened.log" 'Documents/report-final.txt'
pass "search finds a file and opens it"
msg action search >/dev/null
sleep 0.8
text_in "zz top"
key Return
wait_for "$out/opened.log" 'duckduckgo.com/\?q=zz%20top'
pass "search offers the web"
grep -q 'find "report": [1-9]' "$out/shell.log" || fail "no search timing"

msg action power-menu >/dev/null
sleep 0.8
shot power
key Return # Sign out, with a window open: asks first.
sleep 1
shot confirm
! grep -q 'would sign out' "$out/shell.log" || fail "signed out without asking"
key Tab
key Return
wait_for "$out/shell.log" 'would sign out'
pass "signing out asks first when apps are open"

msg action run >/dev/null
sleep 0.8
shot broken
kill -0 "$shell_pid" || fail "a broken panel took the shell with it"
key Escape
click 513 770
see 700 600 $PANEL "Start after a panel failed"
key Escape
grep -q 'asked to break' "$out/shell.log" || fail "the panel did not break"
pass "a broken panel leaves the bars working"

msg action focus-taskbar >/dev/null
sleep 0.5
shot keyboard-bar
key Return
see 700 600 $PANEL "Win+T then Enter opens Start"
key Escape
pass "task bar by keyboard"
sed -n 's/^find "report": [0-9]* rows in \([^:]*\):.*/   search took \1/p' "$out/shell.log" | tail -n 1
# Drag the terminal's button past Firefox: the pins change order.
move 640 300
drag 718 770 770 770
pins="$XDG_CONFIG_HOME/nexus/settings.toml"
for _ in $(seq 30); do
    grep -q "^pins" "$pins" && break
    sleep 0.1
done
python3 - "$pins" <<'PY' || fail "dragging did not reorder the pins"
import sys, tomllib
pins = tomllib.load(open(sys.argv[1], "rb"))["taskbar"]["pins"]
assert pins.index("firefox") < pins.index("org.nexusos.Terminal"), pins
PY
pass "drag reorders the pins"

move 640 300
shot before-maps
key super+ctrl+d
sleep 0.4
shot maps-after-switch
(($(differ_in 200x40+540+0 before-maps maps-after-switch) > 200)) || fail "no workspace maps after a switch"
sleep 1.8
shot maps-gone
(($(differ_in 200x40+540+0 before-maps maps-gone) < 100)) || fail "the workspace maps stayed"
pass "workspace maps appear after a switch and go"
# A window keeps the second workspace: an empty one goes when it is left.
env WAYLAND_DISPLAY="$sock" foot >/dev/null 2>&1 &
sleep 2
key super+ctrl+Left
sleep 2
env WAYLAND_DISPLAY="$sock" foot >/dev/null 2>&1 &
sleep 2
# Drag its title to the second of the maps that come down.
read -r tx ty < <(msg windows | python3 -c 'import json,sys
r=json.load(sys.stdin)["windows"][-1]["rect"]; print(r["x"]+r["w"]//2, r["y"]+16)')
id=$(msg windows | python3 -c 'import json,sys; print(json.load(sys.stdin)["windows"][-1]["id"])')
xdotool mousemove "$tx" "$ty"; sleep 0.2
xdotool mousedown 1; sleep 0.2
xdotool mousemove 640 300; sleep 0.2
xdotool mousemove 640 90; sleep 0.3
shot maps-dragging
xdotool mouseup 1; sleep 0.5
expect "dropping a window on a map sends it there" 1 field "$id" workspace
pass "the maps that come down are drop targets"
move 640 300
sleep 1.5
msg action 'layout-changed German' >/dev/null
sleep 0.5
shot osd-layout
(($(differ_in 300x80+490+660 before-osd osd-layout) > 2000)) || fail "no layout OSD"
pass "keyboard layout pop-up"
stop_comp
