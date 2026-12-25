#!/usr/bin/env bash
# Joined windows: one to six of them, separating again, the gaps and their
# crossing, swapping, windows that come and go, a dialog, full screen, two
# screens, and what is remembered after signing in again.
NEXUS_SMOKE_SCREEN=1920x1080x24
source "$(dirname "$0")/lib.sh"

full() {
    for _ in $(seq 20); do
        xdotool windowsize "$(xdotool search --name '^NexusOS$' | head -n 1)" 1920 1080 2>/dev/null || true
        sleep 0.5
        [[ $(msg outputs) == *'"rect":{"x":0,"y":0,"w":1280,'* ]] || return 0
    done
    fail "the screen stayed small"
}
join() { msg action join-windows >/dev/null; sleep 0.6; }
joined() { msg outputs | python3 -c 'import json,sys; print(str(json.load(sys.stdin)["outputs"][0]["joined"]).lower())'; }
# none_overlap: the windows that are joined, against each other.
apart() {
    msg windows | python3 -c '
import json, sys
r = [w["rect"] for w in json.load(sys.stdin)["windows"] if w["state"] == "joined" and not w["minimized"]]
for i, a in enumerate(r):
    for b in r[i + 1:]:
        if a["x"] < b["x"] + b["w"] and b["x"] < a["x"] + a["w"] and a["y"] < b["y"] + b["h"] and b["y"] < a["y"] + a["h"]:
            sys.exit(f"overlap {a} {b}")
print("apart", len(r))'
}
near() { # WHAT WANT GOT: within a terminal cell
    local d=$(($2 - $3))
    ((d > -24 && d < 24)) || fail "$1: wanted about $2, got $3"
}

start_comp
full
start_shell
declare -a old
for n in 1 2 3 4 5 6; do open_foot $n; done
for n in 1 2 3 4 5 6; do old[n]=$(rect $n); done
work=$(msg outputs | python3 -c 'import json,sys; r=json.load(sys.stdin)["outputs"][0]["work_area"]; print(r["w"], r["h"])')
read -r W H <<<"$work"

# The button at the end of the task bar, and Win+J.
click 1886 1056
expect "the button joins" true joined
click 1886 1056
expect "and separates" false joined
key super+j
expect "Win+J joins" true joined
key super+j
expect "Win+J separates" false joined
pass "the task bar button and Win+J"
sleep 1
shot free
join
expect "joined" true joined
for n in 1 2 3 4 5 6; do expect "window $n" joined field $n state; done
expect "six apart" "apart 6" apart
sleep 1
shot six
# Frames while the gap between six windows is dragged to and fro.
read -r x y w h <<<"$(rect 1)"
mark=$(wc -l <"$log")
move $((x + w + 6)) 300
xdotool mousedown 1
for i in $(seq 120); do
    xdotool mousemove $((x + w + 6 + (i % 40 < 20 ? i % 20 : 20 - i % 20) * 12)) 300
    sleep 0.016
done
xdotool mouseup 1
sleep 0.8
tail -n +$((mark + 1)) "$log" | python3 -c '
import re, sys
us = sorted(int(v) for v in re.findall(r"frame drawn us=(\d+)", re.sub(r"\x1b\[[0-9;]*m", "", sys.stdin.read())))
print(f"INFO frames {len(us)}: median {us[len(us) // 2] / 1000:.1f} ms, 95th {us[len(us) * 95 // 100] / 1000:.1f} ms, worst {us[-1] / 1000:.1f} ms")'
expect "apart after dragging to and fro" "apart 6" apart
join
for n in 1 2 3 4 5 6; do
    expect "window $n separated" floating field $n state
    expect "window $n back" "${old[n]}" rect $n
done
pass "six join without overlapping and each goes back"

join
for n in 6 5 4 3 2; do
    msg close $n >/dev/null
    sleep 0.8
    expect "$((n - 1)) apart" "apart $((n - 1))" apart
    shot "n$((n - 1))"
done
near "one fills" $((W - 24)) "$(field 1 rect.w)"
pass "closing, the rest share the space: 5 to 1"

open_foot 7
expect "a new one joins" joined field 7 state
sleep 0.8
read -r x y w h <<<"$(rect 1)"
near "half" $((W / 2 - 18)) "$w"
# The gap: hover, drag, double click.
gx=$((x + w + 6))
move $gx $((y + 300))
sleep 0.4
shot seam-hover
drag $gx $((y + 300)) $((gx + 250)) $((y + 300)) seam-held
sleep 0.6
near "left grew" $((w + 250)) "$(field 1 rect.w)"
expect "apart after the drag" "apart 2" apart
move $((gx + 250)) $((y + 300))
xdotool click --repeat 2 --delay 90 1
sleep 0.8
near "the middle is back" "$w" "$(field 1 rect.w)"
pass "the gap resizes both; a double click puts the middle back"

key super+alt+Right
sleep 0.6
(($(field 1 rect.w) > w)) || fail "Win+Alt+Right did not move the gap"
key super+alt+Left
sleep 0.6
pass "Win+Alt+arrows move the gap"

# Three: the crossing of the gaps resizes both ways.
open_foot 8
sleep 0.8
read -r ax ay aw ah <<<"$(rect 1)"
read -r bx by bw bh <<<"$(rect 7)"
read -r cx cy cw ch <<<"$(rect 8)"
top=$(($(field 8 rect.y) - 6))
drag $((ax + aw + 6)) $top $((ax + aw + 126)) $((top + 100)) crossing
sleep 0.8
near "crossing, width" $((aw + 120)) "$(field 1 rect.w)"
near "crossing, height" $((bh + 100)) "$(field 7 rect.h)"
expect "apart after the crossing" "apart 3" apart
pass "the crossing resizes both ways"

# Swap by title bar; dropped anywhere else it goes back.
one=$(rect 1)
read -r ax ay aw ah <<<"$one"
read -r bx by bw bh <<<"$(rect 7)"
drag $((ax + 100)) $((ay + 20)) $((bx + 100)) $((by + 100)) swap-hint
sleep 0.8
near "swapped: 7 where 1 was" "$ax" "$(field 7 rect.x)"
near "swapped: 1 where 7 was" "$bx" "$(field 1 rect.x)"
there=$(rect 1)
read -r ax ay aw ah <<<"$there"
drag $((ax + 100)) $((ay + 20)) $((ax + 140)) $((ay + 30))
sleep 0.8
expect "dropped elsewhere it goes back" "$there" rect 1
pass "a title bar dropped on a window swaps them; elsewhere it goes back"

# Minimise, restore, full screen, maximise.
msg minimize 8 >/dev/null
sleep 0.8
expect "without the minimised one" "apart 2" apart
msg restore 8 >/dev/null
sleep 0.8
expect "back again" "apart 3" apart
before=$(rect 7)
msg restore 7 >/dev/null
sleep 0.3
key super+Up
expect "maximised" maximized field 7 state
key super+Down
expect "back to its place" joined field 7 state
sleep 0.8
expect "the same place" "$before" rect 7
pass "minimised ones leave and return; maximised comes back to its place"

# A window that cannot be small, and one of one size.
env WAYLAND_DISPLAY="$sock" foot -o cursor.blink=no -a sized -W 150x10 >"$out/wide.log" 2>&1 &
wait_for "$log" "window opened id=9 "
sleep 1
expect "apart with a wide one" "apart 4" apart
shot wide

# Remembered after signing out and in.
stop_comp
start_comp again
full
start_shell
open_foot 1
expect "joined after signing in" true joined
expect "and takes the window" joined field 1 state
join
expect "separate" false joined
pass "joining is remembered with the session over"
stop_comp

start_comp two NEXUS_OUTPUTS=2 NEXUS_SCALE=1.25
full
start_shell
open_foot 1
open_foot 2
msg action join-windows >/dev/null
sleep 0.8
expect "two apart on a scaled screen" "apart 2" apart
msg action window-to-right-output >/dev/null
sleep 0.8
expect "moved to the other screen it floats" floating field 2 state
expect "and the one left fills" "apart 1" apart
shot two-screens
pass "each screen is joined by itself"
stop_comp

# A dialog, a window of one size and one with a large smallest size, from GTK.
if ! python3 -c 'import ctypes; ctypes.CDLL("libgtk-3.so.0")' 2>/dev/null; then
    echo "SKIP [$name]: no GTK 3 in this image"
else
    cat >"$out/windows.py" <<'PY'
import ctypes

gtk = ctypes.CDLL("libgtk-3.so.0")
gtk.gtk_init(None, None)
gtk.gtk_window_new.restype = ctypes.c_void_p
for f in ("gtk_window_set_title", "gtk_window_set_transient_for"):
    getattr(gtk, f).argtypes = [ctypes.c_void_p, ctypes.c_void_p]
for f in ("gtk_widget_set_size_request", "gtk_window_set_default_size"):
    getattr(gtk, f).argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int]
gtk.gtk_window_set_resizable.argtypes = [ctypes.c_void_p, ctypes.c_int]
gtk.gtk_widget_show_all.argtypes = [ctypes.c_void_p]


def window(title):
    w = gtk.gtk_window_new(0)
    gtk.gtk_window_set_title(w, title)
    gtk.gtk_window_set_default_size(w, 400, 300)
    return w


large = window(b"large")
gtk.gtk_widget_set_size_request(large, 1300, 200)
gtk.gtk_widget_show_all(large)
dialog = window(b"dialog")
gtk.gtk_window_set_transient_for(dialog, large)
gtk.gtk_widget_show_all(dialog)
fixed = window(b"fixed")
gtk.gtk_widget_set_size_request(fixed, 300, 200)
gtk.gtk_window_set_resizable(fixed, 0)
gtk.gtk_widget_show_all(fixed)
gtk.gtk_main()
PY
    of() { # TITLE KEY
        local id
        id=$(msg windows | python3 -c 'import json,sys; print(next(w["id"] for w in json.load(sys.stdin)["windows"] if w["title"] == sys.argv[1]))' "$1")
        field "$id" "$2"
    }
    rm "$HOME/.local/state/nexusos/joined.json"
    start_comp gtk
    full
    open_foot 1
    join
    env WAYLAND_DISPLAY="$sock" GDK_BACKEND=wayland WAYLAND_DEBUG=1 python3 -I "$out/windows.py" >"$out/gtk.log" 2>&1 &
    wait_for "$log" "window opened id=4 "
    sleep 1.5
    expect "a dialog floats" floating of dialog state
    expect "a window of one size floats" floating of fixed state
    expect "the large one joins" joined of large state
    w=$(of large rect.w)
    ((w >= 1248)) || fail "the large window got $w, less than its smallest"
    w=$(field 1 rect.w)
    ((w <= 1920 - 1248 - 36)) || fail "the other did not give way: $w"
    sleep 0.5
    shot large
    pass "dialogs and fixed windows float; a large window gets its size and the other gives way"
    before=$(rect 1)
    msg restore 1 >/dev/null
    msg action fullscreen >/dev/null
    expect "full screen" "0 0 1920 1080" rect 1
    msg action fullscreen >/dev/null
    expect "back from full screen" "$before" rect 1
    pass "full screen and back to its place"
    stop_comp
fi

# Two screens of different scale, and one of them taken away.
screens() { # second enabled
    msg "{\"cmd\":\"configure-outputs\",\"outputs\":[{\"name\":\"winit\",\"enabled\":true,\"x\":0,\"y\":0,\"scale\":1.0},{\"name\":\"winit-2\",\"enabled\":$1,\"x\":960,\"y\":0,\"scale\":1.5}]}" >/dev/null
    sleep 1
}
rm -f "$HOME/.local/state/nexusos/joined.json"
start_comp unplug NEXUS_OUTPUTS=2
full
screens true
open_foot 1
open_foot 2
join
msg action window-to-right-output >/dev/null
move 1400 500
open_foot 3
msg action join-windows >/dev/null
sleep 1
on=$(field 3 output)
[[ $on == winit-2 ]] || fail "the third window is on $on"
expect "joined on the second screen" joined field 3 state
expect "apart on both" "apart 3" apart
screens false
expect "moved to the screen that is left" winit field 3 output
expect "and joined there with the others" "apart 3" apart
screens true
expect "plugged in again" "apart 3" apart
pass "two scales, and a screen unplugged while joined"
stop_comp

# The switch in Settings: a workspace joins without being asked to.
rm -f "$HOME/.local/state/nexusos/joined.json"
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[windows]\njoin = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
start_comp fresh
full
open_foot 1
open_foot 2
expect "the first joins by itself" joined field 1 state
expect "and the second" joined field 2 state
expect "side by side" "apart 2" apart
rm -f "$XDG_CONFIG_HOME/nexus/settings.toml"
pass "new workspaces join when Settings says so"
stop_comp
