#!/usr/bin/env bash
# The keyring after signing in by PIN or face: greetd's PAM file as postinst
# writes it, the real nexus-authd, pam_gnome_keyring and gnome-keyring-daemon.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }
for need in gnome-keyring-daemon strace; do
    command -v $need >/dev/null || { echo "SKIP [$name]: no $need here"; exit 0; }
done
[[ -e /usr/lib/x86_64-linux-gnu/security/pam_gnome_keyring.so ]] ||
    { echo "SKIP [$name]: no pam_gnome_keyring here"; exit 0; }
source "$(dirname "$0")/keyring.bash"

pin=739150264813 pin2=482615937048
work=/tmp/keyring-e2e
rm -rf "$work" && mkdir -m 755 "$work"
install_modules
account kiran 4244
account meena 4245
account bala 4243
id _greetd >/dev/null 2>&1 || useradd -r -M _greetd
id _nexus-face >/dev/null 2>&1 || useradd -r -M _nexus-face
for user in kiran meena; do
    rm -rf "/home/$user/.local/share/keyrings" "/tmp/rt-$user"
    install -d -m 700 -o $user -g $user "/tmp/rt-$user"
done

# The login screen: greetd's file as postinst writes it. Only the include is
# our own: Debian's login without its session lines, which want a real seat.
greetd_file "$work/greetd"
load_postinst
nexus_greetd_pam "$work/greetd" || fail "postinst refused the file"
sed -i -e 's/^@include login$/@include nexus-test-login/' \
    -e "s|pam_nexus_face.so mark|& socket=$work/faced.sock|" "$work/greetd"
install -m 644 "$work/greetd" /etc/pam.d/nexus-test-greetd
printf '%s\n' 'auth requisite pam_nologin.so' '@include common-auth' '@include common-account' \
    >/etc/pam.d/nexus-test-login
install -m 644 "$root/distro/overlay/etc/pam.d/nexus-authd" /etc/pam.d/nexus-authd

python3 -I "$root/tools/dev/smoke/keyring_mocks.py" "$work" face </dev/null >"$out/faced.log" 2>&1 &
wait_for "$out/faced.log" ready

# Looks at every argument and environment while the test runs.
python3 -I -c '
import glob, sys, time
words = [w.encode() for w in sys.stdin.read().split()]
seen = set()
print("watching", flush=True)
while True:
    for path in glob.glob("/proc/[0-9]*/cmdline") + glob.glob("/proc/[0-9]*/environ"):
        try:
            text = open(path, "rb").read()
        except OSError:
            continue
        if path not in seen and any(w in text for w in words):
            seen.add(path)
            print("FOUND in", path, repr(text[:600]), flush=True)
' < <(printf '%s\n' "$pw" "$pin" "$pin2") >"$out/watch.log" 2>&1 &
watcher=$!
wait_for "$out/watch.log" watching

state=/var/lib/nexus-authd-key run=/run/nexus-authd-key
rm -rf "$state" "$run"
# The service is strace's child, which outlives a killed strace.
trap 'pkill -KILL -x nexus-authd || true; kill $(jobs -p) 2>/dev/null || true; remove_accounts' EXIT
daemon() {
    rm -f /run/nexus-authd.sock
    # Under strace for every argument and environment of what it starts, and
    # with no more locked memory than its unit allows.
    strace -f -qq -A -e trace=execve -v -s 4096 -o "$out/exec.log" \
        setpriv --bounding-set=-ipc_lock prlimit --memlock=1048576 \
        "$bin/nexus-authd" --socket /run/nexus-authd.sock --state "$state" --run "$run" \
        --face-socket "$work/faced.sock" >>"$out/authd.log" 2>&1 &
    tracer=$!
    expect "the service" yes sh -c 'test -S /run/nexus-authd.sock && echo yes'
}
stop_daemon() {
    { pkill -KILL -x nexus-authd && wait "$tracer"; } 2>/dev/null || true
}
# As after a start of the computer: nothing in memory, /run empty.
restart() {
    stop_daemon
    rm -rf "$run"
    daemon
}
daemon

as() { local uid; uid=$(id -u "$1"); shift; setpriv --reuid="$uid" --regid="$(id -g "#$uid" 2>/dev/null || echo "$uid")" --clear-groups "$@"; }
# ask USER VERB ACCOUNT [WORD...], as USER
ask() {
    local who="$1"
    shift
    printf '%s\0' "$@" | as "$who" python3 -I -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.connect("/run/nexus-authd.sock"); s.sendall(sys.stdin.buffer.read()); s.shutdown(socket.SHUT_WR)
got=b""
while piece := s.recv(4096): got += piece
print("password" if got.startswith(b"password ") else got.decode().strip())'
}
is() { [[ $1 == "$2" ]] || fail "$3: wanted '$2', got '$1'"; }

# sign_in USER ANSWER: what greetd does. Says "in" or "refused", and for a
# sign-in whether the login keyring is open, locked or not there.
sign_in() {
    local who="$1" said
    cat >"$work/look.sh" <<LOOK
setpriv --reuid=$who --regid=$who --clear-groups env -i PATH=/usr/bin:/bin HOME=/home/$who \
    XDG_RUNTIME_DIR=/tmp/rt-$who timeout 20 dbus-run-session -- sh -c '
    gnome-keyring-daemon --start --components=secrets >/dev/null
    dbus-send --session --print-reply=literal --dest=org.freedesktop.secrets \
        /org/freedesktop/secrets/collection/login org.freedesktop.DBus.Properties.Get \
        string:org.freedesktop.Secret.Collection string:Locked 2>/dev/null || echo absent'
pkill -KILL -u $who -f gnome-keyring-daemon
LOOK
    said=$(printf %s "$2" | XDG_RUNTIME_DIR=/tmp/rt-$who timeout 60 \
        python3 -I "$root/tools/dev/smoke/pam_run.py" nexus-test-greetd "$who" "sh $work/look.sh" 2>>"$out/pam.log")
    printf '%s\n' "$said" >>"$out/pam.log"
    case "$said" in
        *auth=0*"boolean false"*) echo "in, open" ;;
        *auth=0*"boolean true"*) echo "in, locked" ;;
        *auth=0*absent*) echo "in, no keyring" ;;
        *auth=0*) echo "in, ?" ;;
        *) echo refused ;;
    esac
}
P() { printf '\001%s' "$1"; }
face=$'\002'
# Root asks, and compares the answer with the account's password.
root_gets() { # [PIN]
    printf '%s\0' "$pw" keyring kiran "$@" | python3 -I -c 'import socket,sys
password, _, rest = sys.stdin.buffer.read().partition(b"\0")
s=socket.socket(socket.AF_UNIX); s.connect("/run/nexus-authd.sock"); s.sendall(rest); s.shutdown(socket.SHUT_WR)
got=b""
while piece := s.recv(4096): got += piece
print("the password" if got == b"password %d\n" % len(password) + password else got.decode().split()[0])'
}

# An account that never signed in with its password has no login keyring, and
# a failure to get the password must not make one.
is "$(ask kiran set kiran "$pw" "$pin")" ok "set the PIN"
restart
is "$(ask kiran at-start kiran "$pw" 1)" ok "PIN at start-up"
restart
is "$(sign_in kiran "$(P "$pin")")" "in, no keyring" "PIN with nothing held, on a new account"
[[ ! -e /home/kiran/.local/share/keyrings/login.keyring ]] || fail "a keyring was made without the password"
is "$(ask kiran at-start kiran "$pw" 0)" ok "not at start-up"
is "$(ask kiran remove kiran "$pw")" ok "remove"
restart
is "$(root_gets)" no "an account with neither PIN nor face"

is "$(sign_in kiran "$pw")" "in, open" "the password opens the keyring"
is "$(root_gets)" no "nothing is kept without a PIN or a face"
is "$(ask kiran set kiran "$pw" "$pin")" ok "set"
[[ $(sed -n 's/^VmLck:[^0-9]*\([0-9]*\).*/\1/p' "/proc/$(pgrep -x nexus-authd)/status") -ge 4 ]] ||
    fail "the password held is not locked in memory"
is "$(sign_in kiran "$(P "$pin")")" "in, open" "PIN: the keyring opens"
is "$(sign_in kiran "$face")" "in, open" "face: the keyring opens"
is "$(sign_in kiran "$(P "$pin2")")" refused "a wrong PIN"
is "$(sign_in kiran nonsense)" refused "a wrong password"
is "$(sign_in kiran "")" refused "nothing"
is "$(sign_in kiran "$pin")" refused "the PIN typed as the password"
pass "after the password, PIN and face open the keyring"

is "$(root_gets)" "the password" "root"
is "$(root_gets "$pin")" "the password" "root with the PIN"
is "$(root_gets "$pin2")" no "root with a wrong PIN"
for who in kiran bala _greetd _nexus-face; do
    is "$(ask $who keyring kiran)" denied "$who asks for the password"
    is "$(ask $who keyring kiran "$pin")" denied "$who asks with the PIN"
done
pass "only root is given the password; not the account itself, another, or a sign-in service"

# A face and no PIN.
is "$(sign_in meena "$pw")" "in, open" "password"
sleep 1
is "$(sign_in meena "$face")" "in, open" "face without a PIN: the keyring opens"
pass "an account with a face alone"

restart
is "$(sign_in kiran "$(P "$pin")")" refused "after a start the PIN waits for the password"
is "$(sign_in kiran "$face")" "in, locked" "a face, with nothing held"
is "$(ask kiran at-start kiran "$pw" 1)" ok "PIN at start-up"
restart
is "$(sign_in kiran "$(P "$pin")")" "in, locked" "PIN at start-up: signs in and the keyring asks"
is "$(root_gets "$pin")" no "nothing is held after a start"
pass "after a start nothing is held: in, and the keyring asks"

again() { is "$(ask kiran used kiran "$pw")" ok "password used"; is "$(root_gets)" "the password" "held"; }
again
printf 'kiran:%s-new\n' "$pw" | chpasswd
is "$(root_gets)" no "password changed"
is "$(sign_in kiran "$(P "$pin")")" "in, locked" "PIN after a change of password"
printf 'kiran:%s\n' "$pw" | chpasswd
is "$(root_gets)" no "and it stays forgotten"
again
passwd -l kiran >/dev/null
is "$(root_gets)" no "locked account"
passwd -u kiran >/dev/null
for i in 1 2 3 4 5; do sign_in kiran "$(P "$pin2")" >/dev/null; done
is "$(root_gets)" no "nothing held after five wrong PINs"
is "$(sign_in kiran "$face")" "in, locked" "a face after five wrong PINs"
again
is "$(ask kiran remove kiran "$pw")" ok "remove"
is "$(root_gets)" no "nothing held"
is "$(sign_in kiran "$(P "$pin")")" refused "a removed PIN"
pass "forgotten with: a changed password, five wrong PINs, the PIN; not given while locked"

stop_daemon
is "$(sign_in kiran "$pw")" "in, open" "password without the service"
is "$(sign_in kiran "$(P "$pin")")" refused "PIN without the service"
is "$(sign_in kiran "$face")" "in, locked" "face without the service"
pass "without the service the password works and opens the keyring"

# Nowhere written, shown or passed on. The greps below name what they look for,
# so the watch ends first.
kill "$watcher"; wait "$watcher" 2>/dev/null || true
grep -q -- '--pam-helper' "$out/exec.log" || fail "strace saw nothing"
! grep -aF -e "$pw" -e "$pin" -e "$pin2" "$out/exec.log" || fail "a secret in an argument or environment"
! grep -q FOUND "$out/watch.log" || fail "a secret in the arguments of some process: $(cat "$out/watch.log")"
! grep -rlaF -e "$pw" -e "$pin" -e "$pin2" "$out" "$state" "$work" "/tmp/rt-kiran" || fail "a secret in a file or log"
pass "password and PIN are in no log, file, argument or environment"
