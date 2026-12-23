#!/usr/bin/env bash
# X11 applications get the same frame and window management.
source "$(dirname "$0")/lib.sh"

start_comp
display=":$(stat_of xwayland_display)"
[[ $display =~ ^:[0-9]+$ ]] || fail "no Xwayland"
DISPLAY=$display xterm -geometry 80x24 -title "an X11 terminal" >"$out/xterm.log" 2>&1 &
wait_for "$log" 'window opened id=1 '
sleep 1
expect "x11 flag" true field 1 x11
expect "decorated" true field 1 decorated
expect "title" "an X11 terminal" field 1 title
shot xterm
read -r x y w h <<<"$(rect 1)"
drag $((x + 100)) $((y + 20)) $((x + 160)) $((y + 70))
expect "X11 move" "$((x + 60))" field 1 rect.x
key super+Left
expect "X11 snap" snapped-left field 1 state
sleep 1
shot snapped
key super+Right
expect "X11 restore" floating field 1 state
key super+Up
expect "X11 maximize" "0 0 1280 800" rect 1
sleep 1
shot maximized
key super+Down
sleep 0.5
DISPLAY=$display xeyes >"$out/xeyes.log" 2>&1 &
wait_for "$log" 'window opened id=2 '
sleep 0.8
shot xeyes
key alt+F4
wait_for "$log" 'window closed id=2'
expect "the other window is still there" 1 stat_of windows
msg close 1
wait_for "$log" 'window closed id=1'
alive "X11 windows closed"
pass "X11 windows are framed, moved, snapped, maximized and closed"

# Clipboard from X11 to Wayland.
DISPLAY=$display xterm >"$out/xterm2.log" 2>&1 &
wait_for "$log" 'window opened id=3 '
echo "from wayland" | WAYLAND_DISPLAY=$sock wl-copy
sleep 0.5
alive "selection with an X11 window"
pass "X11 and Wayland selections coexist"
stop_comp
