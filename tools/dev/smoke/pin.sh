#!/usr/bin/env bash
# PIN sign-in with the real nexus-authd, PAM module and PAM.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }

# Test values for this container's own throw-away accounts.
pw=nx-pin-test
for u in asha:4242 bala:4243; do
    id "${u%:*}" >/dev/null 2>&1 || useradd -u "${u#*:}" -m "${u%:*}"
    echo "${u%:*}:$pw" | chpasswd
done
install -m 644 "${CARGO_TARGET_DIR:-$root/target}/release/libpam_nexus_pin.so" /usr/lib/x86_64-linux-gnu/security/pam_nexus_pin.so
for f in nexus-lock nexus-authd polkit-1; do install -m 644 "$root/distro/overlay/etc/pam.d/$f" "/etc/pam.d/$f"; done
mkdir -p /tmp/pin-bin && cp "$bin/nexus-lock" /tmp/pin-bin/ && chmod -R 755 /tmp/pin-bin

state=/var/lib/nexus-authd-test run=/run/nexus-authd-test
rm -rf "$state" "$run"
daemon() {
    "$bin/nexus-authd" --socket /run/nexus-authd.sock --state "$state" --run "$run" >>"$out/authd.log" 2>&1 &
    authd=$!
    expect "the service" yes sh -c 'test -S /run/nexus-authd.sock && echo yes'
}
daemon
as() { local uid; uid=$(id -u "$1"); shift; setpriv --reuid="$uid" --regid="$uid" --clear-groups "$@"; }
# ask USER VERB ACCOUNT [WORD...], as USER
ask() {
    local who="$1"
    shift
    printf '%s\0' "$@" | as "$who" python3 -I -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.connect("/run/nexus-authd.sock"); s.sendall(sys.stdin.buffer.read()); s.shutdown(socket.SHUT_WR)
print(s.recv(64).decode(), end="")'
}
# What the lock screen does with a typed text.
unlock() { printf %s "$1" | as asha /tmp/pin-bin/nexus-lock --pam-helper nexus-lock asha 2>/dev/null; }
is() { [[ $1 == "$2" ]] || fail "$3: wanted '$2', got '$1'"; }

is "$(ask asha status asha)" none "no PIN at first"
is "$(ask asha set asha wrong-password 2468)" no "set with a wrong password"
is "$(ask asha set asha "$pw" 12)" bad-pin "a PIN of two"
is "$(ask asha set asha "$pw" 2468)" ok "set"
is "$(ask asha status asha)" "set 0" "status"
! as asha ls "$state" >/dev/null 2>&1 || fail "a user can look into the PIN folder"
! grep -rqF 2468 "$state" || fail "the PIN is stored as it is"
is "$(ask bala status asha)" denied "another user reads it"
is "$(ask bala check asha 2468)" denied "another user tests it"
is "$(ask bala set asha "$pw" 1111)" denied "another user sets it"
pass "set with the password only; others can neither read, set nor test it"

is "$(unlock 2468)" "NEXUS-PAM YES" "the PIN unlocks"
is "$(unlock "$pw")" "NEXUS-PAM YES" "the password unlocks"
is "$(unlock 1111)" "NEXUS-PAM NO" "a wrong PIN"
# The same for administrator actions, with polkit's own service file.
cp "$root/tools/dev/smoke/pam_ask.py" /tmp/pin-bin/
admin() { as asha python3 -I /tmp/pin-bin/pam_ask.py polkit-1 asha "$1" 2>/dev/null; }
is "$(admin 2468)" YES "the PIN for an administrator action"
is "$(admin "$pw")" YES "the password for an administrator action"
is "$(admin nonsense-word)" NO "a wrong word for an administrator action"
is "$(admin "")" NO "nothing at all for an administrator action"
for i in 2 3; do unlock 1111 >/dev/null; done
# The service is ended between tries: the count is on disk.
kill -KILL "$authd"; wait "$authd" 2>/dev/null || true
daemon
for i in 4 5; do unlock 1111 >/dev/null; done
is "$(ask asha status asha)" "off 0" "five wrong PINs"
is "$(unlock 2468)" "NEXUS-PAM NO" "the right PIN after five wrong"
is "$(unlock "$pw")" "NEXUS-PAM YES" "the password after five wrong"
is "$(unlock 2468)" "NEXUS-PAM YES" "the PIN after the password"
pass "five wrong PINs switch it off, over a restart too, until the password"

# As after a restart of the computer.
rm -f "$run"/*
is "$(unlock 2468)" "NEXUS-PAM NO" "the PIN before the password was used"
is "$(ask asha at-start asha "$pw" 1)" ok "allow at start-up"
is "$(unlock 2468)" "NEXUS-PAM YES" "the PIN at start-up, when chosen"
is "$(ask asha at-start asha "$pw" 0)" ok "not at start-up"
is "$(unlock "$pw")" "NEXUS-PAM YES" "password"
pass "after a start the password comes first, unless chosen otherwise"

passwd -l asha >/dev/null
is "$(unlock 2468)" "NEXUS-PAM NO" "a PIN on a locked account"
passwd -u asha >/dev/null
chage -E 0 asha
is "$(unlock 2468)" "NEXUS-PAM NO" "a PIN on an expired account"
chage -E -1 asha
is "$(unlock 2468)" "NEXUS-PAM YES" "and back"
kill "$authd"; wait "$authd" 2>/dev/null || true
is "$(unlock 2468)" "NEXUS-PAM NO" "a PIN without the service"
is "$(unlock "$pw")" "NEXUS-PAM YES" "the password without the service"
daemon
is "$(ask asha remove asha "$pw")" ok "remove"
is "$(unlock 2468)" "NEXUS-PAM NO" "a removed PIN"
! grep -qF "$pw" "$out/authd.log" || fail "the password is in a log"
kill "$authd"
pass "locked and expired accounts have no PIN; the password works without the service"
