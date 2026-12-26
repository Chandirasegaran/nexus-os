#!/usr/bin/env bash
# The programs that see passwords cannot be dumped or read by their own user,
# and the clipboard is closed while the screen is locked.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }

# The login screen needs somebody who can sign in.
id asha >/dev/null 2>&1 || useradd -u 4242 -m -c "Asha R" -s /bin/bash asha

# A display that never answers, so that each program stays where it starts.
chmod 755 "$XDG_RUNTIME_DIR"
python3 -I -c 'import os, socket, sys, time
s = socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); os.chmod(sys.argv[1], 0o666); s.listen(16)
time.sleep(60)' "$XDG_RUNTIME_DIR/mute" &
expect "the mute display" yes sh -c "test -S '$XDG_RUNTIME_DIR/mute' && echo yes"
mkdir -p "/tmp/secrets-bin" && cp "$bin"/nexus-{lock,ask,greeter} /tmp/secrets-bin/ && chmod -R 755 /tmp/secrets-bin
as_user() { exec setpriv --reuid=4299 --regid=4299 --clear-groups env -i \
    XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" WAYLAND_DISPLAY="$XDG_RUNTIME_DIR/mute" HOME=/tmp NEXUS_ASK_DEMO=1 "$@"; }
owner() { stat -c %u "/proc/$1/environ"; }
as_user sleep 30 &
expect "an ordinary program is its user's to read" 4299 owner $!
for program in nexus-lock nexus-ask nexus-greeter; do
    as_user "/tmp/secrets-bin/$program" >"$out/$program.log" 2>&1 &
    pid=$!
    expect "$program is not dumpable" 0 owner "$pid"
    # The owner is root's for a moment after the change of user too, before
    # the program has done anything, so wait for its limit.
    expect "$program leaves no core file" yes sh -c "grep -qE '^Max core file size +0 +0' /proc/$pid/limits && echo yes"
    kill "$pid"
done
# The PAM helper, waiting for a password on its input.
mkfifo "$out/in"
as_user /tmp/secrets-bin/nexus-lock --pam-helper nexus-lock root <"$out/in" >/dev/null 2>&1 &
pid=$!
exec 8>"$out/in"
expect "the PAM helper is not dumpable" 0 owner "$pid"
exec 8>&-
pass "lock, password window, greeter and PAM helper: not dumpable, no core files"

tap_only
start_comp "" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
pw=nx-lock-test
echo "root:$pw" | chpasswd
install -m 644 "$root/distro/overlay/etc/pam.d/nexus-lock" /etc/pam.d/nexus-lock
export USER=root
paste_() { WAYLAND_DISPLAY=$sock timeout 3 wl-paste -n 2>/dev/null || true; }
copy() { printf %s "$1" | WAYLAND_DISPLAY=$sock timeout 20 wl-copy >/dev/null 2>&1; }
primary() { WAYLAND_DISPLAY=$sock timeout 3 wl-paste -n -p 2>/dev/null || true; }
copy clip-before
printf primary-before | WAYLAND_DISPLAY=$sock timeout 20 wl-copy -p >/dev/null 2>&1
expect "the clipboard" clip-before paste_
expect "the selection" primary-before primary
msg action lock >/dev/null
expect "lock" true stat_of locked
sleep 1
[[ -z $(paste_) ]] || fail "the clipboard is read while locked: $(paste_)"
[[ -z $(primary) ]] || fail "the selection is read while locked"
copy intruder || true
printf intruder | WAYLAND_DISPLAY=$sock timeout 3 wl-copy -p >/dev/null 2>&1 || true
[[ -z $(paste_) ]] || fail "something can be read after setting it while locked: $(paste_)"
sleep 1.5
xdotool type --delay 20 "$pw"
key Return
expect "unlock" false stat_of locked
expect "the clipboard is as before" clip-before paste_
expect "the selection is as before" primary-before primary
pass "while locked the clipboard cannot be read or set, and it is kept"
stop_comp
