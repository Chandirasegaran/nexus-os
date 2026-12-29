#!/usr/bin/env bash
# PIN sign-in with the real nexus-authd, PAM module and PAM.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }

# Test values for this container's own throw-away accounts.
pw=nx-pin-test
# The login screen of a later scenario shows every account there is.
id bala >/dev/null 2>&1 || trap 'kill $(jobs -p) 2>/dev/null || true; userdel -rf bala 2>/dev/null || true' EXIT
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
    # A socket left by a service that is gone would pass for this one's.
    rm -f /run/nexus-authd.sock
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
# What the lock screen does with a typed text: as a password, or as a PIN.
unlock() { printf %s "$1" | as asha /tmp/pin-bin/nexus-lock --pam-helper nexus-lock asha 2>/dev/null; }
enter_pin() { unlock $'\001'"$1"; }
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

is "$(enter_pin 2468)" "NEXUS-PAM YES" "the PIN unlocks"
# Each way takes only its own secret.
for i in 1 2 3 4 5 6; do is "$(unlock 2468)" "NEXUS-PAM NO" "the PIN typed as the password"; done
is "$(ask asha status asha)" "set 0" "no try is used up as a password"
is "$(enter_pin "$pw")" "NEXUS-PAM NO" "the password typed as a PIN"
# What the sign-in screens ask: the person, and the login screen.
id _greetd >/dev/null 2>&1 || useradd -r -M _greetd
is "$(ask asha offer asha)" "ready 4" "offered, with the length"
is "$(ask asha auto asha wrong 0)" no "not switched off with a wrong password"
is "$(ask asha auto asha)" ok "still on"
sleep 3 # past the wait after a wrong password
is "$(ask asha auto asha "$pw" 0)" ok "switched off"
is "$(ask asha auto asha)" no "and says so"
is "$(ask _greetd offer asha)" ok "off: no length for the login screen"
is "$(ask _greetd auto asha)" denied "nor the switch"
is "$(ask asha auto asha "$pw" 1)" ok "on again"
is "$(ask _greetd offer asha)" "ready 4" "offered to the login screen"
# A PIN from before the length was kept: Enter once, then it is known.
sed -i 4d "$state/4242"
is "$(ask asha offer asha)" ok "an old PIN, no length"
is "$(enter_pin 1111)" "NEXUS-PAM NO" "a wrong one"
is "$(ask asha offer asha)" ok "a wrong PIN tells no length"
is "$(enter_pin 2468)" "NEXUS-PAM YES" "the right one"
is "$(ask asha offer asha)" "ready 4" "the length from the next right PIN on"
is "$(ask _greetd status asha)" denied "the login screen learns no more"
is "$(ask _greetd check asha 2468)" denied "the login screen tests a PIN"
is "$(ask bala offer asha)" denied "another user asks"
is "$(unlock "$pw")" "NEXUS-PAM YES" "the password unlocks"
is "$(enter_pin 1111)" "NEXUS-PAM NO" "a wrong PIN"
# The same for administrator actions, with polkit's own service file.
cp "$root/tools/dev/smoke/pam_ask.py" /tmp/pin-bin/
admin() { as asha python3 -I /tmp/pin-bin/pam_ask.py polkit-1 asha "$1" 2>/dev/null; }
is "$(admin $'\001'2468)" YES "the PIN for an administrator action"
is "$(admin "$pw")" YES "the password for an administrator action"
is "$(admin 2468)" NO "the PIN typed as the password of an administrator"
is "$(admin nonsense-word)" NO "a wrong word for an administrator action"
is "$(admin "")" NO "nothing at all for an administrator action"
for i in 1 2 3; do enter_pin 1111 >/dev/null; done
# The service is ended between tries: the count is on disk.
kill -KILL "$authd"; wait "$authd" 2>/dev/null || true
daemon
for i in 4 5; do enter_pin 1111 >/dev/null; done
is "$(ask asha status asha)" "off 0" "five wrong PINs"
is "$(ask asha offer asha)" "off 0" "no PIN offered after five wrong"
is "$(enter_pin 2468)" "NEXUS-PAM NO" "the right PIN after five wrong"
is "$(unlock "$pw")" "NEXUS-PAM YES" "the password after five wrong"
is "$(enter_pin 2468)" "NEXUS-PAM YES" "the PIN after the password"
pass "five wrong PINs switch it off, over a restart too, until the password"

# As after a restart of the computer.
rm -f "$run"/*
is "$(ask asha offer asha)" password-first "no PIN offered after a start"
is "$(enter_pin 2468)" "NEXUS-PAM NO" "the PIN before the password was used"
is "$(ask asha at-start asha "$pw" 1)" ok "allow at start-up"
is "$(enter_pin 2468)" "NEXUS-PAM YES" "the PIN at start-up, when chosen"
is "$(ask asha at-start asha "$pw" 0)" ok "not at start-up"
is "$(unlock "$pw")" "NEXUS-PAM YES" "password"
pass "after a start the password comes first, unless chosen otherwise"

passwd -l asha >/dev/null
is "$(enter_pin 2468)" "NEXUS-PAM NO" "a PIN on a locked account"
passwd -u asha >/dev/null
chage -E 0 asha
is "$(enter_pin 2468)" "NEXUS-PAM NO" "a PIN on an expired account"
chage -E -1 asha
is "$(enter_pin 2468)" "NEXUS-PAM YES" "and back"
kill "$authd"; wait "$authd" 2>/dev/null || true
is "$(enter_pin 2468)" "NEXUS-PAM NO" "a PIN without the service"
is "$(unlock "$pw")" "NEXUS-PAM YES" "the password without the service"
daemon
is "$(ask asha remove asha "$pw")" ok "remove"
is "$(enter_pin 2468)" "NEXUS-PAM NO" "a removed PIN"
! grep -qF "$pw" "$out/authd.log" || fail "the password is in a log"
kill "$authd"
pass "locked and expired accounts have no PIN; the password works without the service"
