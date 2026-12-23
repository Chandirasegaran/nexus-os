#!/usr/bin/env bash
# The lock screen with the real lock program and real PAM.
source "$(dirname "$0")/lib.sh"
# Changes an account's password: only inside a throw-away container.
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }

# A test value for this container's own root account.
pw=nx-lock-test
echo "root:$pw" | chpasswd
install -m 644 "$root/distro/overlay/etc/pam.d/nexus-lock" /etc/pam.d/nexus-lock
export USER=root

magenta() { # shot name: pixels of the window behind the lock
    convert "$out/$1.png" -fill black +opaque '#FF00FF' -fill white -opaque '#FF00FF' \
        -format '%[fx:int(mean*w*h)]' info:
}
hidden() { shot "$1"; [[ $(magenta "$1") == 0 ]] || fail "$2: the desktop shows ($1.png)"; }
locker() { pgrep -n -f "^$bin/nexus-lock\$" || pgrep -n -x nexus-lock || true; }
lock() { msg action lock >/dev/null; expect "lock" true stat_of locked; sleep "${1:-1.5}"; }
enter() { [[ -z $1 ]] || xdotool type --delay 20 "$1"; key Return; }
helper() { printf '%s' "$1" | "$bin/nexus-lock" --pam-helper nexus-lock root; }

[[ $(helper "$pw") == "NEXUS-PAM YES" ]] || fail "PAM refuses the right password"
[[ $(helper wrong) == "NEXUS-PAM NO" ]] || fail "wrong password"
[[ $(helper "") == "NEXUS-PAM NO" ]] || fail "empty password"
[[ $(helper "$pw "; true) == "NEXUS-PAM NO" ]] || fail "password with a space added"
[[ $(helper "$(printf 'x%.0s' $(seq 600))") == "NEXUS-PAM NO" ]] || fail "600 bytes"
chage -E 0 root
[[ $(helper "$pw") == "NEXUS-PAM NO" ]] || fail "expired account"
chage -E -1 root
passwd -l root >/dev/null
[[ $(helper "$pw") == "NEXUS-PAM NO" ]] || fail "locked account"
passwd -u root >/dev/null
chage -d 0 root
[[ $(helper "$pw") == "NEXUS-PAM EXPIRED" ]] || fail "expired password: $(helper "$pw")"
chage -d "$(date +%F)" root
pass "PAM: right, wrong, empty, too long, expired and locked"

start_comp "" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
open_foot 1 -o colors.background=ff00ff --maximized
move 640 400
sleep 0.5
shot before
[[ $(magenta before) -gt 100000 ]] || fail "the test window is not magenta: $(magenta before)"

lock
hidden locked "locked"
# A notice arriving now is counted on the lock screen, not shown.
for _ in 1 2; do
    dbus-send --session --type=method_call --dest=org.freedesktop.Notifications \
        /org/freedesktop/Notifications org.freedesktop.Notifications.Notify \
        string:test uint32:0 string: string:secret-summary string:secret-body \
        array:string: dict:string:variant: int32:1000
done
sleep 1
hidden noticed "after a notice"
(($(differ_in 400x160+440+150 locked noticed) > 100)) || fail "the notices are not counted"
! WAYLAND_DISPLAY=$sock timeout 5 grim "$out/grim.png" 2>/dev/null || fail "screen capture works while locked"
[[ $(msg close 1 2>&1 || true) == *"screen is locked"* ]] || fail "a window can be closed while locked"
key alt+F4
key alt+Tab
key super+d
expect "the window stays" 1 stat_of windows
# Right password, but typed into nothing while the empty one is refused.
enter ""
sleep 0.5
enter wrong-one
sleep 3
expect "a wrong password" true stat_of locked
hidden wrong "after a wrong password"
enter "$pw"
expect "the right password" false stat_of locked
sleep 0.5
shot after
[[ $(magenta after) -gt 100000 ]] || fail "the window is not back after unlocking"
pass "locks over the window; wrong and empty are refused, right unlocks"

# Lock during a drag and with a key held down.
move 640 14; xdotool mousedown 1; move 500 300
xdotool keydown a
lock
hidden drag "locked during a drag"
xdotool keyup a; xdotool mouseup 1
move 640 400; xdotool click 1
hidden drag2 "after letting go"
for _ in $(seq 20); do key BackSpace; done
enter "$pw"
expect "unlock after a drag" false stat_of locked
pass "locking during a drag and with a key down"

# Kill, stop and crash the lock program, at different moments.
sleep 0.5
msg action lock >/dev/null
expect "lock" true stat_of locked
signals=(KILL STOP SEGV ABRT)
ended=0
for i in $(seq 100); do
    pid=""
    for _ in $(seq 100); do pid=$(locker); [[ -n $pid ]] && break; sleep 0.02; done
    sleep "0.$(printf '%02d' $((RANDOM % 30)))"
    if [[ -n $pid ]] && kill "-${signals[i % 4]}" "$pid" 2>/dev/null; then ended=$((ended + 1)); fi
    hidden kill "lock program ended, try $i"
done
((ended >= 90)) || fail "only $ended of 100 signals reached a lock program"
expect "still locked" true stat_of locked
alive "after ending the lock program 100 times"
sleep 2
hidden restarted "after the restarts"
enter "$pw"
expect "unlock after the restarts" false stat_of locked
pass "$ended times killed, stopped or crashed: never a desktop pixel, and it still unlocks"

! grep -qF "$pw" "$log" || fail "the password is in the log"
stop_comp
pass "the password is in no log"
