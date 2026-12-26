#!/usr/bin/env bash
# The face sign on the lock and login screen, the button in the password window
# and the camera mark, light and dark. The camera and the model are made up.
# accounts
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/face.bash"

export NEXUS_VIDEO_DIR=$face
conf="$XDG_CONFIG_HOME/nexus/settings.toml"
mkdir -p "$(dirname "$conf")" /var/lib/nexus/greeter
chmod 1733 /var/lib/nexus/greeter
export GREETD_SOCK="$XDG_RUNTIME_DIR/greetd.sock"
# A greetd that takes a password, and for the face mark asks the face service,
# as pam_nexus_face would (that module itself is face.sh's).
cat >"$out/greetd.py" <<'NX_PY'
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
def face(user):
    s = socket.socket(socket.AF_UNIX); s.connect("/run/nexus-faced.sock")
    s.sendall(b"verify\0" + user.encode() + b"\0unlock\0\n")
    said = s.makefile("rb").read()
    print("face", user, said.decode().strip(), flush=True)
    return said == b"yes\n"
while True:
    c, _ = srv.accept()
    try:
        while True:
            m = json.loads(take(c, struct.unpack("=I", take(c, 4))[0]))
            kind = m["type"]
            if kind == "create_session":
                user = m["username"]; r = {"type": "auth_message", "auth_message_type": "secret", "auth_message": "Password:"}
            elif kind == "post_auth_message_response":
                good = face(user) if m["response"] == "\x02" else m["response"] == "nx-face-test"
                r = {"type": "success"} if good else {"type": "error", "error_type": "auth_error", "description": "no"}
            else:
                r = {"type": "success"}
            print(kind, r["type"], flush=True)
            b = json.dumps(r).encode()
            c.sendall(struct.pack("=I", len(b)) + b)
    except (EOFError, OSError):
        pass
NX_PY
python3 -I "$out/greetd.py" >"$out/greetd.log" 2>&1 &

lock() { msg action lock >/dev/null; expect "lock" true stat_of locked; sleep 2; }
looks() { grep -c . "$face/looks" 2>/dev/null || true; }

[[ $(used root) == ok ]] || fail "the password was not recorded"
printf '[appearance]\ndark = true\n' >"$conf"

# The first-sign-in offer is face-offer.sh's: seen already here.
mkdir -p "$HOME/.local/share/nexus"
: >"$HOME/.local/share/nexus/face-offered"
start_comp mark NEXUS_XWAYLAND=0
start_shell NEXUS_VIDEO_DIR="$face"
# Held at "Look straight": the camera is on, so the mark shows.
scene ""
python3 -I - <<'NX_PY' &
import socket, time
s = socket.socket(socket.AF_UNIX); s.connect("/run/nexus-faced.sock")
s.sendall(b"enrol\0root\0new\0\n")
f = s.makefile("rb")
assert f.readline() == b"allowed\n"
s.sendall(b"go 1\n")
end = time.time() + 4
while time.time() < end:
    words = f.readline().split()
    if words and words[0] == b"frame": f.read(int(words[1]) * int(words[2]))
NX_PY
holder=$!
sleep 2.5
[[ -e $face/camera ]] || fail "the service says nothing about the camera"
shot dark-mark
wait "$holder"
sleep 1
shot dark-mark-gone
[[ ! -e $face/camera && ! -e $face/state/0 ]] || fail "given up, but something stayed"
(($(differ_in 1280x60+0+0 dark-mark dark-mark-gone) > 100)) || fail "no camera mark in the top bar"
kill "$shell_pid" 2>/dev/null || true
stop_comp
pass "the camera mark shows while the camera is on; giving up keeps nothing"

for mode in dark light; do
    printf '[appearance]\ndark = %s\n' "$([[ $mode == dark ]] && echo true || echo false)" >"$conf"
    rm -rf "$face/state/0" /run/nexus-authd-face/*
    scene asha
    learn root asha || fail "learning"
    start_comp "lock-$mode" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0

    # Before the password was used since start-up: no sign, no camera.
    rm -f /run/nexus-authd-face/0
    lock
    key space
    sleep 1.5
    shot "$mode-lock-before"
    expect "still locked" true stat_of locked
    xdotool type --delay 40 "$pw"
    key Return
    expect "the password opens" false stat_of locked

    # A photo: not recognised, and the password is ready.
    [[ $(used root) == ok ]] || fail "the password was not recorded"
    scene asha photo
    lock
    sleep 1
    expect "the cover does not look" true stat_of locked
    key Shift_L
    key BackSpace
    sleep 1
    expect "locked" true stat_of locked
    for _ in $(seq 40); do grep -q . "$face/camera" 2>/dev/null || break; sleep 0.2; done
    sleep 1
    shot "$mode-lock-not-recognised"
    expect "a photo keeps it locked" true stat_of locked
    # Nobody there: the sign looks.
    scene ""
    click 640 325
    sleep 1.5
    shot "$mode-lock-looking"
    sleep 5
    # A click on it looks again, and now it is the person.
    scene asha
    click 640 325
    expect "the face opens" false stat_of locked

    # A service that is gone: no sign, the password works.
    kill "$faced"
    wait "$faced" 2>/dev/null || true
    lock
    key space
    sleep 1.5
    shot "$mode-lock-no-service"
    expect "a dead service opens nothing" true stat_of locked
    xdotool type --delay 40 "$pw"
    key Return
    expect "the password opens" false stat_of locked
    standin
    stop_comp
    pass "$mode lock screen: refused before the password and for a photo; the face opens; no service, the password"

    # The login screen.
    rm -f "$GREETD_SOCK.done"
    scene ""
    printf 'root' >/var/lib/nexus/greeter/last
    log="$out/comp-greet-$mode.log"
    greet() {
        env NEXUS_GREETER="$bin/nexus-greeter" RUST_LOG=info,smithay=warn "$bin/nexus-comp" --greeter >"$log" 2>&1 &
        comp_pid=$!
        wait_for "$log" 'ready socket='
    }
    if [[ -n $(awk -F: '$3 == 0' /etc/passwd) ]] && grep -q . "$face/state/0"; then
        # root is not among the people of a login screen: asha is.
        scene asha
        learn asha asha || fail "learning"
        [[ $(used asha) == ok ]] || fail "the password was not recorded"
        printf 'asha' >/var/lib/nexus/greeter/last
        # What Asha's desktop leaves for the login screen.
        rm -f /var/lib/nexus/greeter/4242.toml
        printf 'dark = %s\naccent = "#F2C230"\nwallpaper = "confluence"\nh24 = true\n' \
            "$([[ $mode == dark ]] && echo true || echo false)" >/var/lib/nexus/greeter/4242.toml
        chown asha /var/lib/nexus/greeter/4242.toml
        scene ""
        greet
        sleep 1.5
        xdotool mousemove 640 400
        xdotool windowfocus --sync "$(xdotool search --name '^NexusOS$' | head -n 1)" 2>/dev/null || true
        sleep 1.5
        shot "$mode-greeter-looking"
        sleep 5
        shot "$mode-greeter-not-recognised"
        kill -0 "$comp_pid" || fail "nobody was there, yet it signed in"
        scene asha
        click 640 325
        status=0
        wait "$comp_pid" || status=$?
        ((status == 0)) || fail "after sign-in by face the compositor left with status $status"
        grep -q "^face asha yes" "$out/greetd.log" || fail "not by the face"
    fi
    pass "$mode login screen: looks, says not recognised, and signs in by face"

    # The password window: a button, only when allowed, never for face unlock's
    # own questions.
    scene asha
    [[ $(used root) == ok ]] || fail "the password was not recorded"
    learn root asha || fail "learning"
    [[ $(ask_face admin root 1) == ok ]] || fail "not allowed"
    printf '#!/bin/sh\nexec env NEXUS_ASK_DEMO=1 %q\n' "$bin/nexus-ask" >"$out/ask.sh"
    chmod +x "$out/ask.sh"
    start_comp "ask-$mode" NEXUS_ASK="$out/ask.sh" NEXUS_LOCKER=/bin/false NEXUS_XWAYLAND=0
    wait_for "$log" 'secure prompt open'
    sleep 1.5
    shot "$mode-ask"
    stop_comp
done
! grep -q panicked "$out"/*.log || fail "a panic was logged"
pass "password window pictured"
