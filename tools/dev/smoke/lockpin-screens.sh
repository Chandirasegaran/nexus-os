#!/usr/bin/env bash
# The password window and the login screen with a PIN.
# accounts
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/lockpin.bash"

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
