#!/usr/bin/env bash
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
