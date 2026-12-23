#!/usr/bin/env bash
# Maximize, snap, seam, restore by drag, resize, title bar buttons, minimize,
# fullscreen.
source "$(dirname "$0")/lib.sh"

start_comp
open_foot 1
floating=$(rect 1)
read -r x y w h <<<"$floating"

key super+Left
expect "Win+Left" snapped-left field 1 state
sleep 0.5
expect "left half" "12 12 622 776" rect 1
key super+Up
expect "Win+Up" snapped-top-left field 1 state
key super+Down
key super+Right
expect "Win+Right from left" floating field 1 state
expect "restored" "$floating" rect 1
key super+Up
expect "Win+Up" maximized field 1 state
expect "maximized" "0 0 1280 800" rect 1
key super+Down
expect "Win+Down" floating field 1 state
pass "Win+arrows walk through snap, maximize and restore"

# Drag to the edges, looking at the preview on the way.
drag $((x + 100)) $((y + 20)) 2 400 hint
expect "drag to left edge" snapped-left field 1 state
shot snapped
(($(differ hint snapped) > 1000)) || fail "no snap preview"
open_foot 2
read -r x2 y2 w2 h2 <<<"$(rect 2)"
drag $((x2 + 100)) $((y2 + 20)) 1278 400
expect "drag to right edge" snapped-right field 2 state
sleep 0.5
shot halves
# The seam: both neighbours follow.
drag 640 300 800 300 seam
expect "seam moves left window" 782 field 1 rect.w
expect "seam moves right window" 806 field 2 rect.x
pass "edge snapping with preview; the seam resizes both neighbours"

# Dragging a snapped window gives it its old size back, under the pointer.
drag 300 30 500 300
expect "restore by drag" floating field 1 state
expect "old width" "$w" field 1 rect.w
read -r x y w h <<<"$(rect 1)"
((x < 500 && x + w > 500 && y <= 300 && y + 40 > 300)) || fail "not under the pointer: $x $y $w $h"
pass "dragging a snapped window restores its size under the pointer"

# Resize from the right and bottom edges, then left and top.
drag $((x + w + 1)) $((y + 200)) $((x + w + 101)) $((y + 200))
read -r _ _ w3 _ <<<"$(rect 1)"
((w3 > w + 60)) || fail "right edge did not resize: $w -> $w3"
right=$((x + w3))
drag $((x - 2)) $((y + 200)) $((x + 98)) $((y + 200))
read -r x4 _ w4 _ <<<"$(rect 1)"
((x4 > x + 50 && x4 + w4 == right)) || fail "left edge resize: x=$x4 w=$w4, right edge should stay $right"
drag $((x4 + 150)) $((y - 3)) $((x4 + 150)) $((y - 63))
read -r _ y5 _ h5 <<<"$(rect 1)"
((y5 < y - 30 && h5 > h + 30)) || fail "top edge did not resize: $y5 $h5"
drag $((x4 + w4)) $((y5 + h5)) 0 0
read -r _ _ w6 h6 <<<"$(rect 1)"
((w6 >= 120 && h6 >= 40)) || fail "shrunk to nothing: $w6 $h6"
pass "resizing from edges and corners, down to a minimum"
key super+Up
key super+Down

# Title bar buttons and double click.
read -r x y w h <<<"$(rect 1)"
click $((x + w - 60)) $((y + 20))
expect "maximize button" maximized field 1 state
click $((1280 - 60)) 20
expect "restore button" floating field 1 state
sleep 0.5
read -r x y w h <<<"$(rect 1)"
move $((x + 10 + 40)) $((y + 20))
xdotool click --repeat 2 --delay 80 1
expect "double click" maximized field 1 state
sleep 0.6
click $((1280 - 96)) 20
expect "minimize button" true field 1 minimized
sleep 0.5
msg restore 1 >/dev/null
expect "restore over IPC" false field 1 minimized
sleep 0.5
read -r x y w h <<<"$(rect 2)"
msg focus 2 >/dev/null
sleep 0.4
read -r x y w h <<<"$(rect 2)"
move $((x + w - 24)) $((y + 20))
sleep 0.3
shot hover
click $((x + w - 24)) $((y + 20))
wait_for "$log" 'window closed id=2'
pass "minimize, maximize, restore and close buttons; double click maximizes"

msg focus 1 >/dev/null
msg action fullscreen >/dev/null
expect "fullscreen" fullscreen field 1 state
expect "fullscreen covers all" "0 0 1280 800" rect 1
sleep 0.5
shot fullscreen
msg action fullscreen >/dev/null
expect "leaves fullscreen" maximized field 1 state
pass "fullscreen and back"
stop_comp
