#!/usr/bin/env bash
# Ctrl twice dims the screen but for a circle on the pointer; anything ends it.
# Ctrl+C and Ctrl+V do not start it, and it can be switched off.
source "$(dirname "$0")/lib.sh"

start_comp
move 300 300
sleep 0.5
shot plain
twice() { xdotool key Control_L; sleep 0.1; xdotool key Control_L; sleep 0.8; }
# A far corner, dimmed or not, and the pointer's own surroundings.
dim() { shot "$1"; [[ $(colour "$1" 1200 700) != $(colour plain 1200 700) ]]; }

twice
dim found || fail "two presses of Ctrl did not dim the screen"
(($(differ_in 30x30+272+285 plain found) == 0)) || fail "the circle around the pointer is not clear"
move 320 300
sleep 0.4
dim moved && fail "moving did not end it"
pass "Ctrl twice shows the pointer, and moving ends it"

twice
dim again || fail "not a second time"
key a
sleep 0.4
dim keyed && fail "a key did not end it"
twice
click 320 300
dim clicked && fail "a click did not end it"
sleep 0.6

key ctrl+c
key ctrl+v
sleep 0.6
dim copied && fail "Ctrl+C then Ctrl+V dimmed the screen"
xdotool key Control_L
sleep 0.7
xdotool key Control_L
sleep 0.5
dim slow && fail "two slow presses dimmed the screen"
pass "keys and clicks end it; Ctrl+C, Ctrl+V and slow presses do not start it"

n=$(grep -c "find the pointer" "$log")
printf '[pointer]\nfind_pointer = false\n' >"$XDG_CONFIG_HOME/nexus-settings.tmp"
mkdir -p "$XDG_CONFIG_HOME/nexus"
mv "$XDG_CONFIG_HOME/nexus-settings.tmp" "$XDG_CONFIG_HOME/nexus/settings.toml"
msg '{"cmd":"reload-config"}' >/dev/null
sleep 0.5
twice
dim off && fail "it showed although switched off"
[[ $(grep -c "find the pointer" "$log") == "$n" ]] || fail "it started although switched off"
pass "switched off in the settings, nothing happens"
stop_comp
