#!/usr/bin/env bash
# The maps that come down while a window is dragged: drop on one and on "New",
# hold to go there, the top edge beside them, out of joined windows, a finger,
# and a second screen.
source "$(dirname "$0")/lib.sh"

spaces() { msg outputs | python3 -c 'import json,sys; o=json.load(sys.stdin)["outputs"][0]; print(o["workspaces"], o["active_workspace"])'; }
# map N COUNT [SCREEN_X SCREEN_W]: the middle of map N of COUNT.
map() { echo "$(((${3:-0}) + (${4:-1280} - ($2 * 114 - 10)) / 2 + $1 * 114 + 52)) 90"; }
# take ID: press on its title bar and move off.
take() {
    local x y w h
    msg restore "$1" >/dev/null
    sleep 0.3
    read -r x y w h <<<"$(rect "$1")"
    move $((x + 120)) $((y + 20))
    xdotool mousedown 1
    sleep 0.15
    move $((x + 140)) $((y + 60))
}
let_go() { xdotool mouseup 1; sleep 0.7; }

start_comp
start_shell
open_foot 1
open_foot 2
take 1
sleep 0.5
shot strip
read -r x y <<<"$(map 1 2)"
move "$x" "$y"
sleep 0.3
shot lit
(($(differ_in 120x80+$((x - 60))+50 strip lit) > 2000)) || fail "the map under the pointer did not light"
let_go
expect "dropped on New" 1 field 1 workspace
expect "one more workspace, still on the first" "2 0" spaces
pass "a window dropped on New goes to a new workspace"

# Hold over the second map: the screen goes there with the window in hand.
take 2
read -r x y <<<"$(map 1 3)"
move "$x" "$y"
sleep 1.3
expect "held, the screen went there" "2 1" spaces
shot held
move 640 400
sleep 0.3
let_go
# The one it came from is empty now and goes, so this one is the first.
expect "the empty one went" "1 0" spaces
expect "and the window came along" 0 field 2 workspace
pass "holding still over a map switches to it"

# Hold on New makes another and goes there.
take 2
read -r x y <<<"$(map 1 2)"
move "$x" "$y"
sleep 1.3
expect "held on New" "2 1" spaces
move 640 400
let_go
expect "there, with the window" "2 1" spaces
expect "window 2 is on it" 1 field 2 workspace
pass "holding over New makes a workspace and goes there"

# The top edge beside the maps still maximises.
take 2
move 200 2
sleep 0.4
let_go
expect "top edge" maximized field 2 state
msg action snap-down >/dev/null
sleep 0.6
pass "the top edge beside the maps maximises"

# Out of joined windows.
open_foot 3
was=$(rect 3)
msg action join-windows >/dev/null
sleep 0.8
expect "joined" joined field 3 state
take 3
read -r x y <<<"$(map 0 3)"
move "$x" "$y"
sleep 0.3
let_go
expect "out of the join it floats" floating field 3 state
expect "on the first workspace" 0 field 3 workspace
pass "a window dragged out of a joined workspace floats"

# A finger: title bar to New.
msg action join-windows >/dev/null
sleep 0.8
read -r x y w h <<<"$(rect 2)"
read -r mx my <<<"$(map 2 3)"
touch_input() { msg "{\"cmd\":\"test\",\"input\":{\"type\":\"$1\",\"finger\":0$2}}" >/dev/null; sleep 0.15; }
touch_input touch-down ",\"x\":$((x + 120)),\"y\":$((y + 20))"
touch_input touch-motion ",\"x\":$((x + 140)),\"y\":$((y + 60))"
touch_input touch-motion ",\"x\":$mx,\"y\":$my"
sleep 0.2
shot finger
touch_input touch-up ""
sleep 0.7
expect "a finger takes it to New" 2 field 2 workspace
pass "a finger drags a window to a map"
stop_comp

rm -f "$HOME/.local/state/nexusos/joined.json"
start_comp two NEXUS_OUTPUTS=2
open_foot 1 -W 40x10
msg action window-to-right-output >/dev/null
sleep 0.8
take 1
sleep 0.4
read -r x y <<<"$(map 1 2 640 640)"
y=50
move "$x" "$y"
sleep 0.3
shot second
let_go
expect "on the second screen" winit-2 field 1 output
expect "in its new workspace" 1 field 1 workspace
pass "each screen has its own maps"
