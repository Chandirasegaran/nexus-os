#!/usr/bin/env bash
# Workspaces, overview, Alt+Tab, show desktop, gestures and hot corners.
source "$(dirname "$0")/lib.sh"

active() { msg outputs | python3 -c 'import json,sys; o=json.load(sys.stdin)["outputs"][0]; print(o["active_workspace"], o["workspaces"])'; }
swipe() { # fingers dx dy
    msg "{\"cmd\":\"test\",\"input\":{\"type\":\"swipe-begin\",\"fingers\":$1}}" >/dev/null
    for _ in 1 2 3 4; do
        msg "{\"cmd\":\"test\",\"input\":{\"type\":\"swipe-update\",\"dx\":$2,\"dy\":$3}}" >/dev/null
        sleep 0.06
    done
}
release() { msg '{"cmd":"test","input":{"type":"swipe-end","cancelled":false}}' >/dev/null; sleep 0.5; }

start_comp
open_foot 1
open_foot 2
read -r x y w h <<<"$(rect 2)"
drag $((x + 100)) $((y + 20)) 300 120

key super+ctrl+d
expect "new workspace" "1 2" active
sleep 0.5
shot ws2
open_foot 3
expect "opened on workspace 2" 1 field 3 workspace
key super+ctrl+Left
expect "Win+Ctrl+Left" "0 2" active
key super+ctrl+Right
expect "Win+Ctrl+Right" "1 2" active
key super+ctrl+F4
expect "close workspace" "0 1" active
expect "its window moved" 0 field 3 workspace
pass "new, switch and close workspace"

msg '{"cmd":"move-to-workspace","id":3,"index":1}' >/dev/null
expect "moved to a new workspace" 1 field 3 workspace
expect "count" "0 2" active

# Fingers: the slide follows, then settles.
sleep 0.5
move 640 400
shot before-swipe
swipe 3 -50 0
sleep 0.3
shot mid-swipe
(($(differ before-swipe mid-swipe) > 10000)) || fail "workspaces did not follow the fingers"
release
expect "three-finger swipe" "1 2" active
swipe 4 80 0
release
expect "four-finger swipe back" "0 2" active
pass "three and four finger swipes follow and switch workspaces"

swipe 3 0 -30
sleep 0.3
shot overview-mid
release
expect "swipe up" true stat_of overview
shot overview
(($(differ overview-mid overview) > 1000)) || fail "overview did not follow the fingers"
swipe 3 0 50
release
expect "swipe down closes" false stat_of overview
swipe 3 0 40
release
expect "swipe down shows desktop" true stat_of show_desktop
sleep 0.6
shot desktop
key super+d
expect "Win+D restores" false stat_of show_desktop
pass "overview and show desktop by gesture"

key super+Tab
expect "Win+Tab" true stat_of overview
sleep 0.6
shot overview-keys
key Escape
expect "Esc closes overview" false stat_of overview
sleep 0.5
# Drag window 1's thumbnail to an empty place: it follows, stays, and the
# window itself moves there too.
key super+Tab
sleep 0.6
shot free-before
read -r x0 y0 _ _ <<<"$(rect 1)"
drag 330 500 420 540 free-held
expect "still open after a free drop" true stat_of overview
sleep 0.4
shot free-dropped
(($(differ free-before free-held) > 1000)) || fail "the window did not follow the pointer"
(($(differ free-held free-dropped) < 40000)) || fail "the window did not stay where it was dropped"
read -r x1 y1 _ _ <<<"$(rect 1)"
[[ "$x0 $y0" != "$x1 $y1" ]] || fail "the window itself did not move"
expect "same workspace" 0 field 1 workspace
key Escape
sleep 0.6
shot free-after
pass "overview: windows can be moved freely"
# Drag window 1's thumbnail to workspace 2 in the strip, then click the other.
key super+Tab
sleep 0.6
# Two windows side by side: opening order, left to right.
read -r sx sy < <(python3 -c 'print(640, 16 + 52)')
drag 330 500 $sx $sy
expect "drag to workspace" 1 field 1 workspace
shot after-drag
click 640 500
expect "click closes overview" false stat_of overview
expect "click focuses" true field 2 focused
pass "overview: Win+Tab, Esc, drag to a workspace, click to choose"

move 640 400
move 0 0
expect "hot corner" true stat_of overview
sleep 0.4
move 640 400
key Escape
expect "closed" false stat_of overview
pass "top left hot corner opens the overview"

msg '{"cmd":"move-to-workspace","id":1,"index":0}' >/dev/null
msg focus 2 >/dev/null
msg focus 1 >/dev/null
sleep 0.4
xdotool keydown alt
xdotool key Tab
sleep 0.6
expect "switcher open" true stat_of switcher
shot switcher
xdotool keyup alt
expect "switcher closed" false stat_of switcher
expect "Alt+Tab goes to the previous window" true field 2 focused
key alt+Tab
expect "and back again" true field 1 focused
pass "Alt+Tab switches in most-recent order"
# The list by mouse while Alt is held: 1 (in front), 2 and 3, from left to
# right in the middle of the screen.
xdotool keydown alt
xdotool key Tab
expect "switcher open" true stat_of switcher
move 420 400
shot switcher-hover
xdotool click 1
expect "a click closes the list" false stat_of switcher
expect "a click picks what it was on" true field 1 focused
xdotool keyup alt
sleep 0.3
expect "letting go of Alt changes nothing" true field 1 focused
xdotool keydown alt
xdotool key Tab
expect "switcher open" true stat_of switcher
click 640 467
expect "a click on the name picks it too" true field 2 focused
xdotool keyup alt
xdotool keydown alt
xdotool key Tab
expect "switcher open" true stat_of switcher
click 60 700
expect "a click beside the list closes it" false stat_of switcher
xdotool keyup alt
expect "and changes nothing" true field 2 focused
key alt+Tab
expect "keys as before" true field 1 focused
pass "Alt+Tab: a window can be clicked"

key super+m
expect "Win+M" true field 1 minimized
expect "all" true field 2 minimized
key super+shift+m
expect "Win+Shift+M" false field 1 minimized
expect "all back" false field 2 minimized
key super+d
expect "Win+D" true stat_of show_desktop
key super+d
pass "minimize all, restore all, show desktop"
stop_comp
