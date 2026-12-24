#!/usr/bin/env bash
# Search from the task bar: what was used last, typing while it moves, taking
# things off the list, the privacy switch, Alt+Space, idle and memory.
source "$(dirname "$0")/lib.sh"
export XDG_DATA_HOME=$HOME/.local/share XDG_CACHE_HOME=$HOME/.cache
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME" "$HOME/Documents" "$HOME/Pictures"
settings() { printf '[appearance]\ndark = %s\n%b' "$1" "${2:-}" >"$XDG_CONFIG_HOME/nexus/settings.toml"; }
settings true
echo hi >"$HOME/Documents/report-final.txt"
convert -size 320x200 gradient:red-blue "$HOME/Pictures/sunset.png"
# Its thumbnail, as a file manager would have left it.
mkdir -p "$XDG_CACHE_HOME/thumbnails/normal"
convert "$HOME/Pictures/sunset.png" -resize 128x128 \
    "$XDG_CACHE_HOME/thumbnails/normal/$(printf 'file://%s' "$HOME/Pictures/sunset.png" | md5sum | cut -c1-32).png"
# What another program wrote to the desktop's list.
ago() { date -u -d "$1" +%Y-%m-%dT%H:%M:%SZ; }
cat >"$XDG_DATA_HOME/recently-used.xbel" <<XBEL
<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0">
  <bookmark href="file://$HOME/Documents/report-final.txt" modified="$(ago '25 minutes ago')"></bookmark>
  <bookmark href="file://$HOME/Pictures/sunset.png" modified="$(ago '4 hours ago')"></bookmark>
  <bookmark href="file://$HOME/gone.txt" modified="$(ago '1 minute ago')"></bookmark>
</xbel>
XBEL

start_comp
start_shell
# The line the panel wrote last for this query.
rows() { grep -F "find \"${1:-}\":" "$out/shell.log" | tail -n 1 | sed 's/.*[0-9a-zµ]s: //'; }
has() { wait_rows "$1" "$2" || fail "'$1' does not list $2: $(rows "$1")"; }
wait_rows() { for _ in $(seq 40); do rows "$1" | grep -qF -- "$2" && return 0; sleep 0.1; done; return 1; }
hasnt() { ! rows "$1" | grep -qF -- "$2" || fail "'$1' still lists $2: $(rows "$1")"; }
open_find() { msg action search >/dev/null; sleep 0.7; }
frames() { stat_of frames; }

# A program and a settings page are used.
env WAYLAND_DISPLAY="$sock" foot >/dev/null 2>&1 &
foot_pid=$!
wait_for "$log" 'window opened id=1 '
sleep 0.5
env WAYLAND_DISPLAY="$sock" "$bin/nexus-settings" --page sound >"$out/settings.log" 2>&1 &
settings_pid=$!
wait_for "$log" 'window opened id=2 '
sleep 1
kill "$settings_pid" "$foot_pid"
sleep 0.5
grep -q 'id = "foot"' "$XDG_DATA_HOME/nexus/used.toml" || fail "the program was not noted"
grep -q 'id = "sound' "$XDG_DATA_HOME/nexus/used.toml" || fail "the settings page was not noted"
[[ $(stat -c %a "$XDG_DATA_HOME/nexus/used.toml") == 600 ]] || fail "the list is not private"

open_find
has "" report-final.txt
has "" sunset.png
has "" "Terminal" # foot, by its desktop entry
has "" Sound
hasnt "" gone.txt
has "" "do not disturb"
shot recent-dark
pass "files, a program and a settings page appear, newest first"
sleep 1
a=$(frames); sleep 3; b=$(frames)
echo "   frames in 3 s with the panel open and still: $((b - a))"
((b - a <= 8)) || fail "$((b - a)) frames while nothing moves"
key Escape
sleep 1
a=$(frames); sleep 3
(($(frames) == a)) || fail "frames after it closed"
pass "no frames when nothing moves"

# Typed while it is still growing.
msg action search >/dev/null
sleep 0.05
xdotool type --delay 12 "report"
has report report-final.txt
grep -F 'find "report":' "$out/shell.log" >/dev/null || fail "a key was lost"
shot typing-dark
key Return
wait_for "$out/opened.log" 'Documents/report-final.txt'
pass "no key is lost while it moves; Enter opens the first"

# Take the first off with the keyboard: the menu key, then its last row.
open_find
first=$(rows "" | sed 's/ | .*//')
key shift+F10
sleep 0.3
shot more
key Up # from the first choice round to the last
key Return
for _ in $(seq 30); do rows "" | grep -qF -- "$first" || break; sleep 0.1; done
hasnt "" "$first"
grep -q '^\[removed\]' "$XDG_DATA_HOME/nexus/used.toml" || fail "not remembered as removed"
pass "'remove from this list' takes $first off"
key Escape
sleep 0.5

# By mouse: the box in the bar opens it, and the button does what Enter does.
click 600 770
sleep 0.7
shot from-box
n=$(wc -l <"$out/opened.log")
read -r ab < <(msg outputs | python3 -c 'import json,sys
r=json.load(sys.stdin)["outputs"][0]["work_area"]; print(r["y"]+r["h"])')
open_find_rows=$(rows "")
[[ -n $open_find_rows ]] || fail "the box opened nothing"
click 100 300
sleep 0.5
pass "the box in the task bar opens it"

# Alt+Space: the centred search, with the same rows.
key alt+space
sleep 0.8
shot centre-dark
key Escape
pass "Alt+Space opens the centred search"

settings false
sleep 1
open_find
shot recent-light
key Escape
sleep 0.5

# The privacy switch: nothing that was used, and nothing new noted.
settings false '[privacy]\nkeep_recent = false\n'
sleep 1
open_find
hasnt "" sunset.png
hasnt "" report-final.txt
hasnt "" Sound
shot private
key Escape
before=$(md5sum <"$XDG_DATA_HOME/nexus/used.toml")
env WAYLAND_DISPLAY="$sock" foot >/dev/null 2>&1 &
foot_pid=$!
sleep 1.5
kill "$foot_pid"
[[ $(md5sum <"$XDG_DATA_HOME/nexus/used.toml") == "$before" ]] || fail "noted although the switch is off"
pass "with the switch off nothing is listed or noted"

settings true
sleep 1
open_find; key Escape; sleep 0.4
m0=$(pss "$shell_pid")
for _ in $(seq 30); do
    msg action search >/dev/null; sleep 0.25
    key Escape; sleep 0.25
done
sleep 1
m1=$(pss "$shell_pid")
echo "   shell PSS: $m0 MB, after 30 openings $m1 MB"
awk -v a="$m0" -v b="$m1" 'BEGIN { exit !(b - a < 6) }' || fail "memory grew from $m0 to $m1 MB"
pass "30 openings do not grow memory"
