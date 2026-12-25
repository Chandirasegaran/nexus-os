#!/usr/bin/env bash
# Settings > Display: screens are dragged and nudged into place, and the
# pointer crosses where their pictures touch. Two screens, then three.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"

# name x y w h of every screen
screens() {
    msg outputs | python3 -c 'import json,sys
for o in sorted(json.load(sys.stdin)["outputs"], key=lambda o: o["name"]):
    r=o["rect"]; print(o["name"], r["x"], r["y"], r["w"], r["h"], end="; ")'
}
# The nested window shows the box around all screens, stretched: a move to a
# place on the desktop.
to() {
    local r b
    read -r r b < <(msg outputs | python3 -c 'import json,sys
o=json.load(sys.stdin)["outputs"]
print(max(a["rect"]["x"]+a["rect"]["w"] for a in o), max(a["rect"]["y"]+a["rect"]["h"] for a in o))')
    move $((($1 * 1280 + r - 1) / r)) $((($2 * 800 + b - 1) / b))
}
pointer() { msg stats | python3 -c 'import json,sys; p=json.load(sys.stdin)["stats"]["pointer"]; print(p[0]//8*8, p[1]//8*8)'; }
# crosses FROM_X FROM_Y TO_X TO_Y
crosses() {
    to "$1" "$2"
    to "$3" "$4"
    expect "the pointer crosses to $3,$4" "$(($3 / 8 * 8)) $(($4 / 8 * 8))" pointer
}

start_comp two NEXUS_OUTPUTS=2
[[ $(screens) == "winit 0 0 640 800; winit-2 640 0 640 800; " ]] || fail "to begin with: $(screens)"
move 300 400
start --page display --row arrange
key super+Up
sleep 0.8
shot page
# The middle of the picture, and how large a desktop pixel is in it.
read -r cx cy width < <(st "'%d %d %d' % (r['arrange']['x'] + 40 - r['arrange']['w'] / 2, r['arrange']['y'] + 13, r['arrange']['w'])")
read -r wx wy < <(origin)
cx=$((wx + cx)) cy=$((wy + cy))
s=$(python3 -c "print(min(($width-32)/1920, 260/1200))")
px() { python3 -c "print(round($1 * $s))"; }

# The second screen goes below the first: from its middle, 640 left and 800 down.
drag $((cx + $(px 320))) "$cy" $((cx + $(px -320))) $((cy + $(px 800))) held
expect "dragged below" "winit 0 0 640 800; winit-2 0 800 640 800; " screens
sleep 0.5
shot below
[[ $(st "a['sheet']") == "" ]] || fail "a mere move asks whether to keep it"
crosses 320 790 320 810
crosses 320 810 320 790
pass "dragged below: the pointer crosses up and down, without a question"

# The arrow keys move the screen taken: 10 pixels, with Shift 1.
go display arrange
key Right
expect "Right moves it by 10" "winit 0 0 640 800; winit-2 10 800 640 800; " screens
key shift+Right
expect "Shift+Right by 1" "winit 0 0 640 800; winit-2 11 800 640 800; " screens
pass "arrow keys move the chosen screen"

read -r wx wy < <(origin)
to $((wx + $(st "int(r['identify']['x'])"))) $((wy + $(st "int(r['identify']['y'])")))
xdotool click 1
sleep 0.5
shot identify
sleep 3.2
shot identified
(($(differ identify identified) > 2000)) || fail "no numbers were shown"
pass "Identify shows numbers, which go away"
quit
stop_comp

start_comp three NEXUS_OUTPUTS=3
move 200 400
start --page display --row arrange
key super+Up
sleep 0.8
shot three
read -r cx cy width < <(st "'%d %d %d' % (r['arrange']['x'] + 40 - r['arrange']['w'] / 2, r['arrange']['y'] + 13, r['arrange']['w'])")
read -r wx wy < <(origin)
cx=$((wx + cx)) cy=$((wy + cy))
s=$(python3 -c "print(min(($width-32)/(1278+426), 260/1200))")
# The third (from 852) goes under the first: left by 852, down by 800.
drag $((cx + $(px 426))) "$cy" $((cx + $(px -426))) $((cy + $(px 800)))
expect "third under the first" "winit 0 0 426 800; winit-2 426 0 426 800; winit-3 0 800 426 800; " screens
sleep 0.5
shot three-after
crosses 200 790 200 810
crosses 420 400 432 400
pass "three screens: all touch, and the pointer crosses both edges"
# The first holds the other two: taken away, nobody may be left alone.
quit
stop_comp
