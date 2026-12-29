# What the face scenarios share: the accounts, the real nexus-authd and polkit,
# and the face service with its made-up camera and model (tools/dev/face-standin).
# Source after lib.sh.
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }
[[ -x $bin/face-standin && -x /usr/lib/polkit-1/polkitd ]] ||
    { echo "SKIP [$name]: no face stand-in or no polkit here"; exit 0; }

# Test values for this container's own throw-away accounts.
pw=nx-face-test
echo "root:$pw" | chpasswd
id asha >/dev/null 2>&1 || useradd -u 4242 -m -c "Asha R" -s /bin/bash asha
echo "asha:$pw" | chpasswd
export USER=root
release=${CARGO_TARGET_DIR:-$root/target}/release
for m in pin face; do
    install -m 644 "$release/libpam_nexus_$m.so" "/usr/lib/x86_64-linux-gnu/security/pam_nexus_$m.so"
done
for f in nexus-lock nexus-lock-face nexus-authd polkit-1; do install -m 644 "$root/distro/overlay/etc/pam.d/$f" "/etc/pam.d/$f"; done

# A system bus of our own, where polkit's user can reach it. A rule stands for
# the password window, which needs a login session that no container has: it
# says yes while the file is there.
bus=/tmp/$name-bus
rm -rf "$bus"
mkdir -m 755 "$bus"
printf '<busconfig><type>system</type><listen>unix:path=%s</listen><auth>EXTERNAL</auth><policy context="default"><allow user="*"/><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>\n' \
    "$bus/socket" >"$out/bus.conf"
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$bus/socket"
dbus-daemon --config-file="$out/bus.conf" --nofork >"$out/bus.log" 2>&1 &
install -m 644 "$root/crates/nexus-faced/data/org.nexusos.face.policy" /usr/share/polkit-1/actions/
allow=$bus/allow
mkdir -p /etc/polkit-1/rules.d
cat >/etc/polkit-1/rules.d/00-nx-face-test.rules <<NX_RULES
polkit.addRule(function(action, subject) {
    if (action.id.indexOf("org.nexusos.face.") == 0) {
        // Held while the file "hold" is there, as a password window that is open.
        try { polkit.spawn(["/bin/sh", "-c", "while [ -e $bus/hold ]; do sleep 0.2; done; test -e $allow"]); return polkit.Result.YES; }
        catch (e) { return polkit.Result.NO; }
    }
});
NX_RULES
sleep 0.3
/usr/lib/polkit-1/polkitd --no-debug >"$out/polkit.log" 2>&1 &

rm -rf /var/lib/nexus-authd-face /run/nexus-authd-face /run/nexus-authd.sock
"$bin/nexus-authd" --socket /run/nexus-authd.sock --state /var/lib/nexus-authd-face --run /run/nexus-authd-face >"$out/authd.log" 2>&1 &
expect "the PIN service" yes sh -c 'test -S /run/nexus-authd.sock && echo yes'
# The password was used since start-up, as at a password sign-in.
used() { # account
    printf '%s\0' used "$1" "$pw" | python3 -I -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.connect("/run/nexus-authd.sock"); s.sendall(sys.stdin.buffer.read()); s.shutdown(socket.SHUT_WR)
print(s.recv(64).decode(), end="")'
}

face=/tmp/$name-face
rm -rf "$face"
mkdir -m 755 "$face"
scene() { printf '%s' "$*" >"$face/scene"; }
scene asha
standin() {
    "$release/face-standin" /run/nexus-faced.sock "$face" >>"$out/faced.log" 2>&1 &
    faced=$!
    expect "the face service" yes sh -c 'test -S /run/nexus-faced.sock && echo yes'
}
standin
: >"$allow"
# face VERB ACCOUNT [WORD...]: one request, the whole answer.
ask_face() {
    printf '%s\0' "$@" | python3 -I -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.connect("/run/nexus-faced.sock"); s.sendall(sys.stdin.buffer.read()+b"\n")
out=b""
while True:
    d=s.recv(64)
    if not d: break
    out+=d
print(out.decode(), end="")'
}
# Learn whoever the scene shows for an account, as the set-up window does.
learn() { # account person [hold]
    python3 -I - "$1" "$2" "$face/scene" <<'NX_PY'
import socket, sys
account, person, scene = sys.argv[1:4]
s = socket.socket(socket.AF_UNIX); s.connect("/run/nexus-faced.sock")
s.sendall(b"enrol\0" + account.encode() + b"\0new\0\n")
f = s.makefile("rb")
open(scene, "w").write(person)
while True:
    words = f.readline().decode().split()
    if not words or words[0] == "failed": sys.exit("not learned: %s" % words)
    if words[0] == "allowed": s.sendall(b"go 1\n")
    elif words[0] == "frame": f.read(int(words[1]) * int(words[2]))
    elif words[0] == "hint":
        turn = {"left": "left", "right": "right", "lean-back": "back"}.get(words[1], "")
        open(scene, "w").write(person + " " + turn)
    elif words[0] == "done": break
open(scene, "w").write(person)
NX_PY
}
