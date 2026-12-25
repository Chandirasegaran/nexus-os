#!/usr/bin/env bash
# The sign-in screens with a PIN: one box takes the PIN or the password.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }

# Test values for this container's own throw-away accounts.
pw=nx-both-test pin=2468
echo "root:$pw" | chpasswd
install -m 644 "${CARGO_TARGET_DIR:-$root/target}/release/libpam_nexus_pin.so" /usr/lib/x86_64-linux-gnu/security/pam_nexus_pin.so
for f in nexus-lock nexus-authd; do install -m 644 "$root/distro/overlay/etc/pam.d/$f" "/etc/pam.d/$f"; done
export USER=root
rm -rf /var/lib/nexus-authd-test /run/nexus-authd-test
daemon() {
    "$bin/nexus-authd" --socket /run/nexus-authd.sock --state /var/lib/nexus-authd-test --run /run/nexus-authd-test >>"$out/authd.log" 2>&1 &
    authd=$!
    expect "the service" yes sh -c 'test -S /run/nexus-authd.sock && echo yes'
}
# ask VERB ACCOUNT [WORD...]
ask() {
    printf '%s\0' "$@" | python3 -I -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.connect("/run/nexus-authd.sock"); s.sendall(sys.stdin.buffer.read()); s.shutdown(socket.SHUT_WR)
print(s.recv(64).decode(), end="")'
}
# Also allowed before the password was used since the start.
new_pin() { [[ $(ask set root "$pw" $pin) == ok && $(ask at-start root "$pw" 1) == ok ]] || fail "no PIN set"; }
daemon
new_pin

conf="$XDG_CONFIG_HOME/nexus/settings.toml"
mkdir -p "$(dirname "$conf")"
# Past the cover, to the box.
lock() { msg action lock >/dev/null; expect "lock" true stat_of locked; sleep 2.5; key space; sleep 1; key BackSpace; }
typed() { xdotool type --delay 40 "$1"; key Return; sleep 1.5; }
stays() { typed "$1"; expect "$2" true stat_of locked; }
unlocks() { typed "$1"; expect "$2" false stat_of locked; sleep 0.5; }
# From the box: the eye, then the button below.
switch() { key Tab; key Tab; key Return; sleep 0.5; }
keys() { xdotool type --delay 40 "$1"; sleep 2; }

start_comp "" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
for theme in light dark; do
    printf '[appearance]\ndark = %s\n' "$([[ $theme == dark ]] && echo true || echo false)" >"$conf"
    lock
    shot "lock-$theme-pin"
    switch
    shot "lock-$theme-password"
    (($(differ "lock-$theme-pin" "lock-$theme-password") > 200)) || fail "the button changes nothing"
    unlocks "$pw" "the password"
done
pass "both ways, light and dark"

lock
switch
for _ in 1 2 3 4 5 6; do stays $pin "the PIN typed as the password"; sleep 2; done
sleep 12
switch
unlocks $pin "the PIN, after six times typed as the password"
pass "a PIN typed as the password is refused and costs no try"

lock
keys 246
expect "a shorter one waits" true stat_of locked
keys 8
expect "the last character opens it" false stat_of locked
lock
keys 1111
expect "a wrong one of full length" true stat_of locked
sleep 2 # PAM is slow to say no, and keys are dropped until it does.
keys $pin
expect "and the right one after it" false stat_of locked
# Typed past the end: the window under the lock gets none of it.
open_foot 1 sh -c "stty -echo -icanon; exec cat >'$out/typed'"
sleep 1
lock
xdotool type --delay 100 ${pin}97531
sleep 2
expect "it opened" false stat_of locked
[[ ! -s $out/typed ]] || fail "keys reached the window: $(cat "$out/typed")"
xdotool type after
sleep 0.5
[[ $(cat "$out/typed") == after ]] || fail "the window has no keyboard: $(cat "$out/typed")"
kill "$foot_pid"
# Four wrong of full length, then the right one: five tries in all would be off.
lock
for _ in 1 2 3 4; do keys 1111; sleep 4; done # past the growing wait
sleep 12
keys $pin
expect "a wrong one costs one try, not more" false stat_of locked
pass "the PIN opens without Enter, once, and nothing typed after it gets through"

lock
stays "$pw" "the password typed as a PIN"
sleep 4 # its first four characters went by themselves
for _ in 1 2 3 4; do keys 1111; sleep 4; done # past the growing wait
sleep 12
shot lock-off
[[ $(ask status root) == "off 1" ]] || fail "five wrong tries: $(ask status root)"
unlocks "$pw" "the password, by itself in the box after five wrong"
pass "the password is not taken as a PIN; five wrong turn to the password"

new_pin
kill "$authd"; wait "$authd" 2>/dev/null || true
lock
shot lock-no-service
unlocks "$pw" "the password without the service"
pass "without the service the password works"
! grep -qF "$pw" "$log" "$out/authd.log" || fail "the password is in a log"
stop_comp
daemon

# The password window.
printf '#!/bin/sh\nexec env NEXUS_ASK_DEMO=1 %q\n' "$bin/nexus-ask" >"$out/ask.sh"
chmod +x "$out/ask.sh"
for theme in light dark; do
    printf '[appearance]\ndark = %s\n' "$([[ $theme == dark ]] && echo true || echo false)" >"$conf"
    start_comp "ask-$theme" NEXUS_ASK="$out/ask.sh" NEXUS_LOCKER=/bin/false NEXUS_XWAYLAND=0
    wait_for "$log" 'secure prompt open'
    sleep 1.5
    shot "ask-$theme-pin"
    switch
    shot "ask-$theme-password"
    (($(differ "ask-$theme-pin" "ask-$theme-password") > 200)) || fail "the password window: the button changes nothing"
    stop_comp
done
pass "the password window has both ways"

# The login screen, with a stand-in greetd that takes the marked PIN only.
id asha >/dev/null 2>&1 || useradd -u 4242 -m -c "Asha R" -s /bin/bash asha
echo "asha:$pw" | chpasswd
[[ $(ask set asha "$pw" $pin) == ok && $(ask at-start asha "$pw" 1) == ok ]] || fail "no PIN for the login screen"
mkdir -p /var/lib/nexus/greeter && chmod 1733 /var/lib/nexus/greeter
export GREETD_SOCK="$XDG_RUNTIME_DIR/greetd.sock"
cat >"$out/greetd.py" <<'PY'
import json, socket, struct, os
srv = socket.socket(socket.AF_UNIX)
srv.bind(os.environ["GREETD_SOCK"]); srv.listen()
def take(c, n):
    b = b""
    while len(b) < n:
        d = c.recv(n - len(b))
        if not d: raise EOFError
        b += d
    return b
while True:
    c, _ = srv.accept()
    try:
        while True:
            m = json.loads(take(c, struct.unpack("=I", take(c, 4))[0]))
            r = {"type": "success"}
            if m["type"] == "create_session":
                r = {"type": "auth_message", "auth_message_type": "secret", "auth_message": "Password:"}
            elif m["type"] == "post_auth_message_response" and m["response"] != "\x012468":
                r = {"type": "error", "error_type": "auth_error", "description": "no"}
            print(m["type"], r["type"], flush=True)
            b = json.dumps(r).encode()
            c.sendall(struct.pack("=I", len(b)) + b)
    except (EOFError, OSError):
        pass
PY
python3 -I "$out/greetd.py" >"$out/greetd.log" 2>&1 &
for theme in light dark; do
    rm -f /var/lib/nexus/greeter/4242.toml
    printf 'dark = %s\n' "$([[ $theme == dark ]] && echo true || echo false)" >/var/lib/nexus/greeter/4242.toml
    chown asha /var/lib/nexus/greeter/4242.toml
    echo asha >/var/lib/nexus/greeter/last
    log="$out/comp-greet-$theme.log"
    env NEXUS_GREETER="$bin/nexus-greeter" RUST_LOG=info,smithay=warn "$bin/nexus-comp" --greeter >"$log" 2>&1 &
    comp_pid=$!
    wait_for "$log" 'ready socket='
    sleep 2
    xdotool mousemove 640 400
    xdotool windowfocus --sync "$(xdotool search --name '^NexusOS$' | head -n 1)" 2>/dev/null || true
    sleep 2
    shot "greeter-$theme-pin"
    switch
    shot "greeter-$theme-password"
    (($(differ "greeter-$theme-pin" "greeter-$theme-password") > 200)) || fail "the login screen: the button changes nothing"
    if [[ $theme == light ]]; then
        typed $pin # as the password: with Enter, and unmarked
        wait_for "$out/greetd.log" 'post_auth_message_response error'
        sleep 2
        switch
    else
        switch
    fi
    keys $pin
    status=0
    wait "$comp_pid" || status=$?
    ((status == 0)) || fail "the PIN did not sign in: $status"
done
pass "the login screen: the PIN is sent marked, the password unmarked"
kill "$authd"
