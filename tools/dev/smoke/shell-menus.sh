#!/usr/bin/env bash
# The menu of the empty desktop (pointer, menu key, corners, a second screen,
# never while locked) and of the top bar.
source "$(dirname "$0")/lib.sh"
PANEL=FBFCFA
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_RUNTIME_DIR/bin"
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
# Stand-ins that say what was asked of them.
for p in nexus-settings nexus-files nexus-terminal; do
    printf '#!/bin/sh\necho "%s $*" >>"%s/asked.log"\n' "$p" "$out" >"$XDG_RUNTIME_DIR/bin/$p"
    chmod +x "$XDG_RUNTIME_DIR/bin/$p"
done
start_comp a NEXUS_LOCKER=true
start_shell
see 2 20 153A30 "top bar"
# The free area: left, top, width, height.
read -r ax ay aw ah < <(msg outputs | python3 -c 'import json,sys
r=json.load(sys.stdin)["outputs"][0]["work_area"]; print(r["x"],r["y"],r["w"],r["h"])')
W=232 H=$((6 * 36 + 12))
rclick() { move "$1" "$2"; xdotool click 3; sleep 0.4; }
# open_at X Y LEFT TOP: right click there, the menu must stand at LEFT,TOP.
open_at() {
    rclick "$1" "$2"
    see $(($3 + 224)) $(($4 + 8)) $PANEL "menu at $1,$2"
    see $(($3 + 224)) $(($4 + H - 8)) $PANEL "whole menu at $1,$2"
}
shut() { key Escape; gone $(($1 + 224)) $(($2 + 100)) $PANEL "menu closed"; }
row() { click $(($1 + 116)) $(($2 + 6 + 36 * $3 + 18)); sleep 0.3; }
asked() { wait_for "$out/asked.log" "^$1\$" "${2:-1}"; }

open_at 400 300 400 300
shot menu-light
shut 400 300
low=$((ay + ah - H - 8)) right=$((ax + aw - W - 8))
open_at $((ax + 1)) $((ay + 1)) $((ax + 8)) $((ay + 6))
shut $((ax + 8)) $((ay + 6))
open_at $((ax + aw - 2)) $((ay + 1)) $right $((ay + 6))
shut $right $((ay + 6))
open_at $((ax + 1)) $((ay + ah - 2)) $((ax + 8)) $low
shut $((ax + 8)) $low
open_at $((ax + aw - 2)) $((ay + ah - 2)) $right $low
shut $right $low
pass "the desktop's menu opens at the pointer and stays whole at all four corners"

open_at 400 300 400 300
click 900 500
gone 624 400 $PANEL "a left click elsewhere closes it"
open_at 400 300 400 300
move 900 500
xdotool click 3
sleep 0.4
gone 624 400 $PANEL "a right click elsewhere closes it"
pass "a click elsewhere closes it"

open_at 400 300 400 300
row 400 300 0
grep -q 'picture = "delta"' "$XDG_CONFIG_HOME/nexus/settings.toml" || fail "no next wallpaper"
open_at 400 300 400 300
row 400 300 1
asked "nexus-settings --page personalize"
open_at 400 300 400 300
row 400 300 2
asked "nexus-settings --page display"
open_at 400 300 400 300
row 400 300 4
asked "nexus-files "
open_at 400 300 400 300
row 400 300 5
asked "nexus-terminal "
pass "its rows: next wallpaper, settings pages, Files, terminal"

move 640 300
key Menu
see 864 320 $PANEL "the menu key with no window in front"
key Down
key Down
key Down
key Return
asked "nexus-settings --page display" 2
pass "menu key and arrows"

move 290 20
rclick 300 20
see $((300 + 224)) $((ay + 6 + 24)) $PANEL "top bar menu"
shot menu-top-bar
row 300 $((ay + 6)) 0
asked "nexus-settings --page personalize --row top-bar"
pass "right click on the top bar"

for x in 260 960; do
    move 640 400
    rclick "$x" 770
    see $((x + 224)) $((ay + ah - 24)) $PANEL "task bar menu at $x"
    shot "menu-task-bar-$x"
    key Escape
    gone $((x + 224)) $((ay + ah - 24)) $PANEL "task bar menu closed"
done
pass "right click on the task bar opens its menu there"
click 40 20
shot menu-about
row 8 $((ay + 6)) 0
asked "nexus-settings --page about"
pass "About this system, from the menu at the top left"

env WAYLAND_DISPLAY="$sock" foot >/dev/null 2>&1 &
sleep 1.5
before=$(grep -c 'desktop-menu' "$log" || true)
key Menu
(($(grep -c 'desktop-menu' "$log" || true) == before)) || fail "the menu key over a window opened the desktop's menu"
pass "the menu key with a window in front is the window's"

msg action lock >/dev/null
expect "locked" true stat_of locked
rclick 100 700
key Menu
(($(grep -c 'desktop-menu' "$log" || true) == before)) || fail "a menu while locked"
pass "nothing while locked"
kill "$shell_pid" 2>/dev/null || true
stop_comp

start_comp two NEXUS_OUTPUTS=2
start_shell
sleep 1
rclick 900 300
see $((900 + 224)) 308 $PANEL "menu on the second screen"
grep -q 'desktop-menu 900 300' "$log" || fail "no place told"
shot menu-second
key Escape
# Its own right edge, not the desktop's.
rclick 1278 300
see $((1280 - 16)) 308 $PANEL "kept whole on the second screen"
pass "the second screen"
kill "$shell_pid" 2>/dev/null || true
stop_comp
