#!/usr/bin/env bash
# Locking with things open: a full-screen window, the start menu, a drag, a
# program that copies the screen.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }

# A test value for this container's own root account.
pw=nx-open-test
echo "root:$pw" | chpasswd
install -m 644 "$root/distro/overlay/etc/pam.d/nexus-lock" /etc/pam.d/nexus-lock
export USER=root
locks() { msg action lock >/dev/null; expect "lock" true stat_of locked; sleep 1.5; }
unlocks() { xdotool type --delay 20 "$pw"; key Return; expect "unlock" false stat_of locked; sleep 0.5; }
colours() { # shot colour: pixels of that colour
    convert -precision 15 "$out/$1.png" -fill black +opaque "$2" -fill white -opaque "$2" -format '%[fx:int(mean*w*h)]' info:
}
hidden() { # what: nothing of any program on the screen
    shot open
    for c in '#FF00FF' '#00FFFF' '#2060C0' '#103060'; do
        [[ $(colours open "$c") -lt 50 ]] || fail "$1: the desktop shows ($c)"
    done
}

tap_only
start_comp "" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
open_foot 1 -o colors.background=ff00ff --fullscreen
move 300 400
shot before
[[ $(colours before '#FF00FF') -gt 100000 ]] || fail "no full-screen window"
locks
hidden "over a full-screen window"
unlocks
pass "locks over a full-screen window"
kill "$foot_pid"
sleep 0.5

env WAYLAND_DISPLAY="$sock" "$bin/examples/probe" window >"$out/probe.log" 2>&1 &
wait_for "$log" 'window opened id=2 '
sleep 1
read -r x y w h <<<"$(rect 2)"
move $((x + 4)) $((y + h - 4))
xdotool mousedown 1
move $((x + 60)) $((y + h - 60))
move $((x + 120)) $((y + h - 100))
wait_for "$out/probe.log" '^drag'
locks
hidden "during a drag and drop"
xdotool mouseup 1
unlocks
pass "locks during a drag and drop"

start_shell
msg action start >/dev/null 2>&1 || key super
sleep 1.5
locks
hidden "with the start menu open"
unlocks
pass "locks with the start menu open"

# A program that takes picture after picture, as a screen share does.
(while :; do
    rm -f "$out/copy.png"
    if WAYLAND_DISPLAY=$sock timeout 5 grim "$out/copy.png" 2>/dev/null; then
        echo "ok $(date +%s%N)"
    else
        echo "no $(date +%s%N)"
    fi
    sleep 0.2
done) >"$out/copies" &
copier=$!
sleep 1.5
grep -q '^ok' "$out/copies" || fail "no copies before the lock"
msg action lock >/dev/null
expect "lock" true stat_of locked
# A picture taken just before may still be on its way out.
sleep 0.7
since=$(date +%s%N)
sleep 2
awk -v t="$since" '$1 == "ok" && $2 > t { bad = 1 } END { exit bad }' "$out/copies" || fail "the screen is copied while locked"
grep -c '^no' "$out/copies" >/dev/null || fail "the copier stopped"
pass "a running screen copy gets nothing once locked"

# Monitors coming and going while locked need real connectors: see
# tools/iso/login_test.py (accounts).
alive "after all of that"
stop_comp
