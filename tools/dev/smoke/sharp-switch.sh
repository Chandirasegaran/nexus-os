#!/usr/bin/env bash
# Switching to 125 % while everything runs: the bars and the open windows paint
# again for the new size, as sharp as if they had started with it.
source "$(dirname "$0")/lib.sh"
size() { printf '[display]\nscale = %s\n' "$1" >"$XDG_CONFIG_HOME/nexus/settings.toml"; msg reload-config >/dev/null; }
mkdir -p "$XDG_CONFIG_HOME/nexus"
size_file="$XDG_CONFIG_HOME/nexus/settings.toml"
printf '[display]\nscale = 1.0\n' >"$size_file"
start_comp
start_shell
WAYLAND_DEBUG=1 WAYLAND_DISPLAY=$sock "$bin/nexus-calc" >"$out/calc.log" 2>&1 &
wait_for "$log" 'window opened id=1 '
sleep 1
size 1.25
sleep 2
grep -q 'preferred_scale(150)' "$out/calc.log" || fail "an open window was not told the new size"
key super+Up
sleep 1.5
move 640 500
sleep 0.5
shot switched
kill "$shell_pid"
wait "$shell_pid" 2>/dev/null || true
start_shell
move 640 500
sleep 1
shot fresh
n=$(differ_in 500x50+0+0 switched fresh)
((n < 40)) || fail "the bar is softer than a new one: $n points differ"
pass "bars and open windows follow a new size"
size 1.0
sleep 1.5
grep -c 'preferred_scale(120)' "$out/calc.log" | grep -q '[2-9]' || fail "not told the way back"
pass "and back"
stop_comp
