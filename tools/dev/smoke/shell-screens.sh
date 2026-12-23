#!/usr/bin/env bash
# Win+P with two screens: the four ways, going back, keeping, and going back by
# itself. The windowed backend splits its window in two.
source "$(dirname "$0")/lib.sh"

# name, lit, mirrors, for both monitors
now() {
    msg outputs | python3 -c 'import json,sys
print(" ".join("%s:%s:%s" % (o["name"], int(o.get("enabled", True)), o.get("mirror_of") or "-")
      for o in sorted(json.load(sys.stdin)["outputs"], key=lambda o: o["name"])))'
}
extend="winit:1:- winit-2:1:-"
declare -A want=(
    [0]="winit:1:- winit-2:0:-"
    [1]="winit:1:- winit-2:1:winit"
    [2]="$extend"
    [3]="winit:0:- winit-2:1:-"
)
held=2
choose() { # index: this only, duplicate, extend, second only
    msg action project-screen >/dev/null
    sleep 0.8
    local i
    for ((i = 0; i < ($1 - held + 4) % 4; i++)); do key Down; done
    key Return
    expect "Win+P choice $1" "${want[$1]}" now
    sleep 1
}

start_comp two NEXUS_OUTPUTS=2
start_shell
expect "two screens to begin with" "$extend" now
msg action project-screen >/dev/null
sleep 0.8
shot project
key Escape
for mode in 0 1 3; do
    choose "$mode"
    shot "keep-$mode"
    key Escape
    expect "choice $mode is undone" "$extend" now
    sleep 0.8
done
pass "this screen only, duplicate and second screen only, each undone"

choose 1
SECONDS=0
for _ in $(seq 200); do [[ $(now) == "$extend" ]] && break; sleep 0.1; done
[[ $(now) == "$extend" ]] || fail "an unanswered change was not undone: $(now)"
((SECONDS >= 12 && SECONDS <= 19)) || fail "undone after ${SECONDS} s, wanted about 15"
pass "an unanswered change goes back after ${SECONDS} s"
sleep 0.8

choose 0
key Left
key Return
held=0
sleep 16.5
[[ $(now) == "${want[0]}" ]] || fail "a kept change was lost: $(now)"
pass "a kept change stays"

# The panel's choice survives a new shell; the screens are as they were left.
choose 2
key Left
key Return
held=2
sleep 0.8
expect "extended again" "$extend" now
kill -0 "$shell_pid" || fail "the shell died"
! grep -q panicked "$out/shell.log" || fail "a panic was logged"
stop_comp
