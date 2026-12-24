#!/usr/bin/env bash
# The login screen against a stand-in greetd, and the start script's fallback.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }

id asha >/dev/null 2>&1 || useradd -u 4242 -m -c "Asha R" -s /bin/bash asha
mkdir -p /var/lib/nexus/greeter
chmod 1733 /var/lib/nexus/greeter
export GREETD_SOCK="$XDG_RUNTIME_DIR/greetd.sock"
cat >"$out/greetd.py" <<'PY'
import json, socket, struct, sys, os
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
            kind = m["type"]
            if kind == "create_session":
                user = m["username"]; r = {"type": "auth_message", "auth_message_type": "secret", "auth_message": "Password:"}
            elif kind == "post_auth_message_response":
                r = {"type": "success"} if m["response"] == "nx-greet-test" else {"type": "error", "error_type": "auth_error", "description": "no"}
            else:
                r = {"type": "success"}
            print(kind, m.get("username", ""), m.get("cmd", ""), r["type"], flush=True)
            b = json.dumps(r).encode()
            c.sendall(struct.pack("=I", len(b)) + b)
    except (EOFError, OSError):
        pass
PY
python3 -I "$out/greetd.py" >"$out/greetd.log" 2>&1 &
wait_greeter() { wait_for "$log" 'ready socket='; sleep 2; xdotool mousemove 640 400; xdotool windowfocus --sync "$(xdotool search --name '^NexusOS$' | head -n 1)" 2>/dev/null || true; sleep 2; }
greeter() { # log name, greeter program
    log="$out/comp-$1.log"
    env NEXUS_GREETER="$2" RUST_LOG=info,smithay=warn "$bin/nexus-comp" --greeter >"$log" 2>&1 &
    comp_pid=$!
}

greeter main "$bin/nexus-greeter"
wait_greeter
shot greeter
key super+l
key alt+F4
alive "shortcuts on the login screen"
xdotool type --delay 20 wrong
key Return
wait_for "$out/greetd.log" 'post_auth_message_response  +error'
wait_for "$out/greetd.log" '^cancel_session'
sleep 1
shot wrong
alive "a wrong password"
! grep -q '^start_session' "$out/greetd.log" || fail "a session was started after a wrong password"
xdotool type --delay 20 nx-greet-test
key Return
status=0
wait "$comp_pid" || status=$?
((status == 0)) || fail "after sign-in the compositor left with status $status"
grep -q "^start_session .*start-session.* success" "$out/greetd.log" || fail "no session was asked for"
! grep -qF nx-greet-test "$log" "$out/greetd.log" || fail "the password is in a log"
pass "wrong is refused, right starts the session and the compositor leaves"

for bad in /bin/false /bin/true-no-such-file "$out/dies.sh"; do
    printf '#!/bin/sh\nkill -SEGV $$\n' >"$out/dies.sh"
    chmod +x "$out/dies.sh"
    greeter bad "$bad"
    status=0
    wait "$comp_pid" || status=$?
    ((status != 0)) || fail "a failing greeter ($bad) looked like a sign-in"
done
pass "a greeter that fails or is missing is never taken for a sign-in"

# The start script: two failures, then the text login.
mkdir -p "$out/fake"
printf '#!/bin/sh\nshift 2\nexec "$@"\n' >"$out/fake/systemd-cat"
printf '#!/bin/sh\necho comp >>%q\nexit 1\n' "$out/tries" >"$out/fake/nexus-comp"
printf '#!/bin/sh\necho "agreety $*" >>%q\n' "$out/tries" >"$out/fake/agreety"
chmod +x "$out"/fake/*
sed "s|/usr/sbin/agreety|$out/fake/agreety|" "$root/distro/overlay/usr/libexec/nexus/greeter" >"$out/start"
PATH="$out/fake:$PATH" bash "$out/start" >"$out/start.log" 2>&1
[[ $(cat "$out/tries") == $'comp\ncomp\nagreety --cmd /usr/libexec/nexus/start-session' ]] || fail "fallback: $(cat "$out/tries")"
pass "after two failures the text login asks for the password"
