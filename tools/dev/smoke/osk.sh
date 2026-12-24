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
start_shell

open_foot 1 --maximized sh -c "stty -echo; exec cat >'$out/typed'"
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

# Type: Shift (once) + a + b -> "Ab", Tamil k -> "க", Enter, Ctrl + d -> EOF.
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
tap_key 2 2   # d -> Ctrl+D (EOF)
sleep 0.5

printf 'Ab\xe0\xae\x95\n' >"$out/wanted"
cmp "$out/typed" "$out/wanted" || fail "typed: $(od -tx1 "$out/typed" 2>/dev/null || cat "$out/typed")"
pass "Shift once, Tamil layout, Enter and Ctrl+D typed into foot"

# Locked screen: a click where a key was must type nothing.
open_foot 2 --maximized sh -c "stty -echo; exec cat >'$out/locked-typed'"
msg action lock >/dev/null
expect "lock" true stat_of locked
sleep 1
tap_key 2 0
sleep 0.5
[[ ! -s $out/locked-typed ]] || fail "keys reached window while locked: $(cat "$out/locked-typed")"
pass "locked screen ignores clicks where the keyboard was"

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
start_shell
msg action on-screen-keyboard >/dev/null
sleep 1
shot osk-turned
pass "800x1280 turned layout captured"
stop_comp
