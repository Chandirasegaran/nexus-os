#!/usr/bin/env bash
# Desktop on-screen keyboard: show/hide, window work area, typing (capital,
# Tamil, Ctrl+D), lock screen protection, dark/light and turned 800x1280.
source "$(dirname "$0")/lib.sh"

mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = true\n[keyboard]\nlayout = "us,in"\nvariant = ",tam"\n' \
    >"$XDG_CONFIG_HOME/nexus/settings.toml"

printf '#!/bin/sh\necho $$ >%q\nexec swaylock -c 112233\n' "$out/lock.pid" >"$out/locker.sh"
chmod +x "$out/locker.sh"

# Exact centre of key (row 0..4, index in row) on a 1280x800 screen above the
# 60 px task bar.
key_xy() {
    python3 -c '
import sys
row, idx = int(sys.argv[1]), int(sys.argv[2])
rows = [
    [2] + [2]*12 + [3],
    [3] + [2]*12,
    [2]*12 + [4],
    [4] + [2]*11 + [3],
    [6, 6, 5, 6, 14, 4, 4, 4, 4, 5],
]
pad, gap, kh = 8.0, 4.0, 46.0
w, bottom = 1280.0, 740.0
top = bottom - (5*kh + 4*gap + 2*pad)
portions = rows[row]
avail = w - 2*pad - (len(portions)-1)*gap
unit = avail / sum(portions)
x = pad + sum(p*unit + gap for p in portions[:idx]) + portions[idx]*unit/2.0
y = top + pad + row*(kh + gap) + kh/2.0
print(f"{int(round(x))} {int(round(y))}")
' "$1" "$2"
}

tap_key() {
    local x y
    read -r x y < <(key_xy "$1" "$2")
    click "$x" "$y"
}

start_comp "" NEXUS_LOCKER="$out/locker.sh" NEXUS_XWAYLAND=0
[[ ! -x $bin/nexus-files ]] || export PATH="$bin:$PATH"
start_shell

open_foot 1 --maximized sh -c "stty -echo -isig; exec cat >'$out/typed'"
h_before=$(field 1 rect.h)

# Show via Super+Ctrl+O and verify the window above shrinks.
key super+ctrl+o
for _ in $(seq 40); do
    h_now=$(field 1 rect.h)
    ((h_now < h_before)) && break
    sleep 0.1
done
h_shown=$(field 1 rect.h)
((h_shown < h_before)) || fail "window did not shrink: $h_before -> $h_shown"
sleep 0.4
shot osk-dark

# Light mode screenshot.
printf '[appearance]\ndark = false\n[keyboard]\nlayout = "us,in"\nvariant = ",tam"\n' \
    >"$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 0.8
shot osk-light
printf '[appearance]\ndark = true\n[keyboard]\nlayout = "us,in"\nvariant = ",tam"\n' \
    >"$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 0.6

# Hide via the Hide key and verify the window gets its full height back.
tap_key 4 9
expect "window height restored" "$h_before" field 1 rect.h

# Show again via nexus-msg.
msg action on-screen-keyboard >/dev/null
expect "window shrinks again" "$h_shown" field 1 rect.h
sleep 0.3

# Type: Shift (once) + a + b -> "Ab", Tamil k -> "க", Enter, Ctrl+C, Ctrl+D -> EOF.
tap_key 3 0   # Shift
tap_key 2 0   # a -> A
tap_key 3 6   # b -> b
key super+space
sleep 0.4
tap_key 2 7   # AC08 in Tamil -> க
key super+space
sleep 0.4
tap_key 2 12  # Enter
tap_key 4 0   # Ctrl
tap_key 3 4   # c -> Ctrl+C
tap_key 4 0   # Ctrl
tap_key 2 2   # d -> flush buffered Ctrl+C
tap_key 4 0   # Ctrl
tap_key 2 2   # d -> Ctrl+D (EOF on empty line)
sleep 0.5

printf 'Ab\xe0\xae\x95\n\x03' >"$out/wanted"
cmp "$out/typed" "$out/wanted" || fail "typed: $(od -tx1 "$out/typed" 2>/dev/null || cat "$out/typed")"
pass "Shift once, Tamil layout, Enter, Ctrl+C and Ctrl+D typed into foot"

# Super tapped twice opens Start; Super+e opens Files (or Super+Tab toggles overview).
shot before-start
tap_key 4 1
tap_key 4 1
sleep 0.4
shot after-start
(($(differ before-start after-start) > 1000)) || fail "double-tapping Super did not open Start"
key Escape
sleep 0.3
if [[ -x $bin/nexus-files ]]; then
    tap_key 4 1  # Super
    tap_key 1 3  # e
    expect "Super+e opens Files" 1 sh -c "'$bin/nexus-msg' windows | python3 -c 'import json,sys; print(sum(1 for w in json.load(sys.stdin)[\"windows\"] if w[\"app_id\"]==\"org.nexusos.Files\"))'"
    fid=$(msg windows | python3 -c 'import json,sys; print(next(w["id"] for w in json.load(sys.stdin)["windows"] if w["app_id"]=="org.nexusos.Files"))')
    msg close "$fid" >/dev/null
    expect "Files closed" 0 sh -c "'$bin/nexus-msg' windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)[\"windows\"]))'"
    pass "Super double-tap opens Start and Super+e opens Files"
else
    tap_key 4 1  # Super
    tap_key 1 0  # Tab
    expect "Super+Tab opens overview" true stat_of overview
    tap_key 4 1  # Super
    tap_key 1 0  # Tab
    expect "Super+Tab closes overview" false stat_of overview
    pass "Super double-tap opens Start and Super+Tab toggles overview"
fi

# Held key while locking: OSK closes, stops repeating, and types nothing after unlock.
foot2_id=$(($(grep -c 'window opened id=' "$log") + 1))
open_foot "$foot2_id" --maximized sh -c "stty -echo -icanon min 1 time 0; exec cat >'$out/locked-typed'"
expect "window shrinks with OSK" "$h_shown" field "$foot2_id" rect.h
read -r rx ry < <(key_xy 4 8)  # Right arrow (repeats while held)
move "$rx" "$ry"
xdotool mousedown 1
sleep 0.5
msg action lock >/dev/null
expect "lock" true stat_of locked
sleep 0.8
n_locked=$(wc -c <"$out/locked-typed")
((n_locked > 0)) || fail "held key did not type before lock"
xdotool mouseup 1
tap_key 2 0
sleep 0.4
[[ $(wc -c <"$out/locked-typed") == "$n_locked" ]] || fail "keys reached window while locked"
kill -USR1 "$(cat "$out/lock.pid")"
expect "unlock" false stat_of locked
sleep 0.6
expect "OSK gone after unlock" "$h_before" field "$foot2_id" rect.h
[[ $(wc -c <"$out/locked-typed") == "$n_locked" ]] || fail "held key kept typing after unlock"
tap_key 2 0
sleep 0.3
[[ $(wc -c <"$out/locked-typed") == "$n_locked" ]] || fail "OSK still present after unlock"
pass "held key stops on lock, keyboard is gone after unlock"

kill "$shell_pid" 2>/dev/null || true
stop_comp

# Turned screen (800x1280).
kill "$xvfb_pid" 2>/dev/null || true
wait "$xvfb_pid" 2>/dev/null || true
exec 8>"$XDG_RUNTIME_DIR/displayfd-turned"
Xvfb -noreset -displayfd 8 -screen 0 800x1280x24 >"$out/xvfb-turned.log" 2>&1 &
xvfb_pid=$!
for _ in $(seq 100); do [[ -s "$XDG_RUNTIME_DIR/displayfd-turned" ]] && break; sleep 0.1; done
export DISPLAY=":$(head -n 1 "$XDG_RUNTIME_DIR/displayfd-turned")"
for _ in $(seq 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done

start_comp turned NEXUS_XWAYLAND=0
xdotool windowsize --sync "$(xdotool search --name '^NexusOS$' | head -n 1)" 800 1280
xdotool mousemove 400 640
expect "800x1280 output" "800 1280" sh -c "'$bin/nexus-msg' outputs | python3 -c 'import json,sys; r=json.load(sys.stdin)[\"outputs\"][0][\"rect\"]; print(r[\"w\"], r[\"h\"])'"
start_shell
msg action on-screen-keyboard >/dev/null
expect "800x1280 work area shrinks for OSK" yes sh -c "
h=\$('$bin/nexus-msg' outputs | python3 -c 'import json,sys; print(json.load(sys.stdin)[\"outputs\"][0][\"work_area\"][\"h\"])')
[ \"\$h\" -lt 1180 ] && echo yes"
sleep 0.5
shot osk-turned
[[ $(identify -format '%wx%h' "$out/osk-turned.png") == 800x1280 ]] || fail "shot size $(identify -format '%wx%h' "$out/osk-turned.png")"
top=$(msg outputs | python3 -c 'import json,sys; w=json.load(sys.stdin)["outputs"][0]["work_area"]; print(w["y"] + w["h"])')
for r in 0 1 2 3 4; do
    y=$((top + 8 + r * 50 + 23))
    [[ $(colour osk-turned 796 "$y") == 14211C ]] || fail "row $r overflows right edge at y=$y: $(colour osk-turned 796 "$y")"
done
[[ $(colour osk-turned 750 $((top + 8 + 50 + 23))) == 1B2C26 ]] || fail "last key of row 1 missing inside 800"
click 760 $((top + 8 + 4 * 50 + 23))
expect "800x1280 work area restored" 1180 sh -c "'$bin/nexus-msg' outputs | python3 -c 'import json,sys; print(json.load(sys.stdin)[\"outputs\"][0][\"work_area\"][\"h\"])'"
pass "800x1280 turned layout captured and all rows fit inside 800"
kill "$shell_pid" 2>/dev/null || true
stop_comp
