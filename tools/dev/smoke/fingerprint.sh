#!/usr/bin/env bash
# accounts
# The reader beside the password, with the real fprintd and libfprint's
# virtual device. Needs fprintd and libpam-fprintd in the container:
#   docker build -t nexusos-unlock-test -f tools/dev/unlock.Dockerfile tools/dev
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }
[[ -e /usr/libexec/fprintd && -e /usr/lib/x86_64-linux-gnu/security/pam_fprintd.so ]] ||
    { echo "SKIP [$name]: no fprintd here (tools/dev/unlock.Dockerfile)"; exit 0; }

# A system bus of our own with polkit, and fprintd with a made-up reader.
# Where polkit's own user can reach it.
bus=/tmp/fingerprint-bus/socket
rm -rf /tmp/fingerprint-bus
mkdir -m 755 /tmp/fingerprint-bus
printf '<busconfig><type>system</type><listen>unix:path=%s</listen><auth>EXTERNAL</auth><policy context="default"><allow user="*"/><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>\n' \
    "$bus" >"$out/bus.conf"
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$bus"
dbus-daemon --config-file="$out/bus.conf" --nofork >"$out/bus.log" 2>&1 &
sleep 0.5
/usr/lib/polkit-1/polkitd --no-debug >"$out/polkit.log" 2>&1 &
reader="$XDG_RUNTIME_DIR/reader"
rm -rf /var/lib/fprint/root
FP_VIRTUAL_DEVICE="$reader" /usr/libexec/fprintd -t >"$out/fprintd.log" 2>&1 &
sleep 1.5
finger() { python3 -I -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(sys.argv[2].encode()); s.close()' "$reader" "SCAN $1" 2>/dev/null; }

install -m 644 "$root/distro/overlay/etc/pam.d/nexus-lock-touch" /etc/pam.d/nexus-lock-touch
# The check that the password was used since start-up is pin.sh's.
sed -i '/pam_nexus_pin/d' /etc/pam.d/nexus-lock-touch
touch_() { timeout 40 "$bin/nexus-lock" --pam-touch nexus-lock-touch root 2>>"$out/touch.log"; }

[[ $(touch_) == "NEXUS-PAM GONE" ]] || fail "no finger enrolled"
timeout 30 fprintd-enroll -f right-index-finger root >"$out/enroll.log" 2>&1 &
enrol=$!
while kill -0 "$enrol" 2>/dev/null; do finger mine || true; sleep 0.4; done
wait "$enrol" || fail "enrolling: $(cat "$out/enroll.log")"

answer() { # fingers to lay on, one after the other
    touch_ >"$out/answer" &
    local job=$!
    for f in "$@"; do
        sleep 1.5
        finger "$f" || true
    done
    wait "$job" || true
    cat "$out/answer"
}
got=$(answer mine)
[[ $got == "NEXUS-PAM YES" ]] || fail "the enrolled finger: $got"
got=$(answer stranger mine)
[[ $got == "NEXUS-PAM YES" ]] || fail "one miss, then the finger: $got"
got=$(answer stranger stranger stranger mine)
[[ $got == "NEXUS-PAM NO" ]] || fail "three misses: $got"
pass "the enrolled finger unlocks; three misses leave the password"

# Administrator actions: an empty answer asks the reader, by polkit's own
# service file, and only once the password was used since start-up.
echo "root:nx-finger-test" | chpasswd
install -m 644 "${CARGO_TARGET_DIR:-$root/target}/release/libpam_nexus_pin.so" /usr/lib/x86_64-linux-gnu/security/pam_nexus_pin.so
for f in nexus-authd polkit-1; do install -m 644 "$root/distro/overlay/etc/pam.d/$f" "/etc/pam.d/$f"; done
rm -rf /var/lib/nexus-authd-finger /run/nexus-authd-finger
rm -f /run/nexus-authd.sock
"$bin/nexus-authd" --socket /run/nexus-authd.sock --state /var/lib/nexus-authd-finger --run /run/nexus-authd-finger >"$out/authd.log" 2>&1 &
expect "the PIN service" yes sh -c 'test -S /run/nexus-authd.sock && echo yes'
admin() { # what is typed, then the finger that comes
    timeout 40 python3 -I "$root/tools/dev/smoke/pam_ask.py" polkit-1 root "$1" >"$out/answer" 2>>"$out/touch.log" &
    local job=$!
    sleep 1.5
    finger "$2" || true
    wait "$job" || true
    cat "$out/answer"
}
[[ $(admin "" mine) == NO ]] || fail "a finger before the password was used"
[[ $(admin nx-finger-test none) == YES ]] || fail "the password for an administrator action"
[[ $(admin "" mine) == YES ]] || fail "the finger for an administrator action"
[[ $(admin "" stranger) == NO ]] || fail "a stranger's finger for an administrator action"
pass "administrator actions: the finger counts after the password was used once"

# The sign on the lock screen: waiting, not recognised, recognised.
pw=nx-finger-test
echo "root:$pw" | chpasswd
install -m 644 "$root/distro/overlay/etc/pam.d/nexus-lock" /etc/pam.d/nexus-lock
export USER=root
start_comp "" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
msg action lock >/dev/null
expect "lock" true stat_of locked
sleep 3
move 1279 0
key Up
sleep 1
shot sign-waiting
# Two breaths of two seconds, then it rests.
sleep 4
before=$(stat_of frames)
sleep 3
resting=$(($(stat_of frames) - before))
echo "   frames over 3 s with the sign at rest: $resting"
((resting <= 1)) || fail "the resting sign draws"
finger stranger
sleep 1.5
shot sign-no
sleep 1.5
shot sign-rest
# Beside the print and beside the cross: the shake left no lines behind.
for beside in 6x60+605+290 8x40+683+330; do
    (($(differ_in $beside sign-waiting sign-rest) == 0)) || fail "the shake left something at $beside"
done
expect "a stranger" true stat_of locked
(($(differ_in 260x60+510+390 sign-waiting sign-no) > 100)) || fail "the miss does not show"
(for i in $(seq 10 40); do import -window root -crop 420x330+430+190 +repage "$out/yes-$i.png"; done) &
shots=$!
finger mine
expect "the finger unlocks" false stat_of locked
stop_comp
pass "the sign: waits without drawing, shows a miss, and the finger unlocks"
