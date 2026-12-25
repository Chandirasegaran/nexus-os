#!/usr/bin/env bash
# Win held, P pressed again and again: the choice moves on, and letting go of
# Win applies it.
source "$(dirname "$0")/lib.sh"

now() {
    msg outputs | python3 -c 'import json,sys
print(" ".join("%s:%s:%s" % (o["name"], int(o.get("enabled", True)), o.get("mirror_of") or "-")
      for o in sorted(json.load(sys.stdin)["outputs"], key=lambda o: o["name"])))'
}
extend="winit:1:- winit-2:1:-"
second="winit:0:- winit-2:1:-"
this="winit:1:- winit-2:0:-"
p() { xdotool key p; sleep 0.4; }

start_comp two NEXUS_OUTPUTS=2
start_shell
expect "two screens to begin with" "$extend" now

# Once: the list opens and stays; nothing changes.
xdotool keydown super
p
sleep 0.6
xdotool keyup super
sleep 1
expect "one press only opens the list" "$extend" now
key Escape
sleep 0.8

# From Extend, one more press is "Second screen only".
xdotool keydown super
p
sleep 0.6
p
shot held
expect "nothing happens while Win is held" "$extend" now
xdotool keyup super
expect "letting go applies it" "$second" now
key Escape
expect "undone" "$extend" now
sleep 0.8

# Round the four and one further: "This screen only".
xdotool keydown super
p
sleep 0.6
p
p
xdotool keyup super
expect "two steps on" "$this" now
key Escape
expect "undone again" "$extend" now
pass "Win held and P again steps through the choices; letting go applies"
kill -0 "$shell_pid" || fail "the shell died"
stop_comp
