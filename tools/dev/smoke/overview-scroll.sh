#!/usr/bin/env bash
# The workspace view with many windows scrolls; the keyboard and the wheel
# belong to a panel that is open over it; nothing is cut on the way out.
source "$(dirname "$0")/lib.sh"
mkdir -p "$HOME/.local/share/applications"
printf '[Desktop Entry]\nType=Application\nName=Zebra\nExec=foot -a zebra -e sleep 900\n' \
    >"$HOME/.local/share/applications/zebra.desktop"
front() { msg windows | python3 -c 'import json,sys; print(*[w["app_id"] for w in json.load(sys.stdin)["windows"] if w["focused"]])'; }
start_comp "" NEXUS_XWAYLAND=0
start_shell
some() { for i in $(seq "$1" "$2"); do open_foot "$i" -a "app$i" -e sleep 900; done; }
some 1 3

key super+Tab
expect "the view opens" true stat_of overview
sleep 1
key Super_L
sleep 1
text_in "zebra"
sleep 1
shot start-over-view
key Return
expect "Enter in Start starts what was found" zebra front
pass "Start can be used over the workspace view"
[[ $(stat_of overview) == false ]] || key Escape
sleep 0.5

some 5 27
key super+Tab
sleep 1
shot opened
# Back to the first window with the keyboard, and open it.
key Home
sleep 0.4
shot first
(($(differ opened first) > 20000)) || fail "the view did not scroll to the first window"
move 640 500
for _ in $(seq 20); do xdotool click 5; done
sleep 0.4
shot wheel
(($(differ first wheel) > 20000)) || fail "the wheel did not scroll the view"
key Home
key Return
expect "Enter opens the chosen window" app1 front
expect "and closes the view" false stat_of overview
pass "many windows: keys and wheel scroll, Enter opens"
stop_comp
