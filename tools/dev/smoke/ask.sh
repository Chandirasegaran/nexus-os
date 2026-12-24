#!/usr/bin/env bash
# The secure prompt against programs that try to get over, under or past it.
# accounts
source "$(dirname "$0")/lib.sh"

printf '#!/bin/sh\nexec env NEXUS_ASK_DEMO=1 %q\n' "$bin/nexus-ask" >"$out/ask.sh"
chmod +x "$out/ask.sh"
magenta() { convert "$out/$1.png" -fill black +opaque '#FF00FF' -fill white -opaque '#FF00FF' \
    -format '%[fx:int(mean*w*h)]' info:; }

start_comp "" NEXUS_ASK="$out/ask.sh" NEXUS_LOCKER=/bin/false NEXUS_XWAYLAND=0
wait_for "$log" 'secure prompt open'
# A window that records what is typed into it, opened under the prompt.
open_foot 1 -o colors.background=ff00ff --maximized sh -c "stty -echo; exec cat >'$out/typed'"
move 640 400
sleep 1
shot prompt
# The picture of the prompt itself, short and with its details.
shot prompt-card
[[ $(magenta prompt) == 0 ]] || fail "the window is not dimmed"
! WAYLAND_DISPLAY=$sock timeout 5 grim "$out/grim.png" 2>/dev/null || fail "screen capture works"
[[ $(msg close 1 2>&1 || true) == *"screen is locked"* ]] || fail "a window can be closed"
WAYLAND_DISPLAY=$sock wtype "virtual" 2>"$out/wtype.log" || true
WAYLAND_DISPLAY=$sock wtype -k Return 2>>"$out/wtype.log" || true
xdotool mousemove 60 60 click 1
key alt+F4
key super+d
xdotool type "typed"
key Return
sleep 0.5
[[ ! -s $out/typed ]] || fail "keys reached the window: $(cat "$out/typed")"
expect "the window stays" 1 stat_of windows
pass "dimmed; clicks, keys, shortcuts, virtual keyboard, capture and IPC are refused"

# Another program's full-screen overlay that insists on the keyboard.
id asha >/dev/null 2>&1 || [[ $(id -u) != 0 ]] || useradd -u 4242 -m asha 2>/dev/null || true
env WAYLAND_DISPLAY="$sock" "$bin/nexus-greeter" >"$out/overlay.log" 2>&1 &
overlay=$!
sleep 2
shot covered
if kill -0 "$overlay" 2>/dev/null; then
    n=$(differ_in 300x40+490+320 prompt covered)
    ((n < 200)) || fail "the prompt was covered ($n pixels changed)"
    pass "an overlay of another program stays under it"
    kill "$overlay"
fi

# Nothing of the clipboard passes the prompt either.
! WAYLAND_DISPLAY=$sock timeout 3 wl-copy intruder >/dev/null 2>&1 || true
[[ -z $(WAYLAND_DISPLAY=$sock timeout 3 wl-paste -n 2>/dev/null || true) ]] || fail "the clipboard is open at the prompt"

# Something was typed, so after Esc the program is replaced: nothing of it stays.
asker() { pgrep -n -x nexus-ask; }
first=$(asker)
key Escape
wait_for "$log" 'secure prompt closed'
for _ in $(seq 50); do [[ $(asker || true) != "$first" && -n $(asker || true) ]] && break; sleep 0.1; done
[[ $(asker) != "$first" ]] || fail "the password window program lived on after typing"
sleep 1
# The new one knows of the cancel: asked again at once, it says no.
[[ $(grep -c 'secure prompt open' "$log") == 1 ]] || fail "the cancel was forgotten over the restart"
pass "after a prompt the program is replaced and remembers the cancel"
shot closed
[[ $(magenta closed) -gt 100000 ]] || fail "still dimmed after Esc: $(magenta closed)"
xdotool type "after"
key Return
sleep 0.5
grep -q after "$out/typed" || fail "the window did not get the keyboard back"
pass "Esc cancels and the window gets the keyboard back"
stop_comp

# A password window program that fails is tried again and again, without end.
printf '#!/bin/sh\necho try >>%q\nexit 1\n' "$out/tries" >"$out/bad.sh"
chmod +x "$out/bad.sh"
start_comp bad NEXUS_ASK="$out/bad.sh" NEXUS_LOCKER=/bin/false NEXUS_XWAYLAND=0
expect "still tried after many failures" yes sh -c "sleep 1; [ \$(wc -l <'$out/tries') -gt 12 ] && echo yes"
stop_comp
pass "a password window that keeps failing is still tried"
