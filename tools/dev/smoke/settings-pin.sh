#!/usr/bin/env bash
# Settings > Accounts: a PIN set, changed and removed through the real
# nexus-authd, and the password changed through the real passwd, as an ordinary
# user. With fprintd in the image, a finger is saved and removed too.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }
source "$(dirname "$0")/settings.bash"

# Test values for this container's own throw-away account. The PIN is long, so
# that no time stamp or process number in a log looks like it.
pw=nx-pin-test
pin=739150264813
pw2=Quartz-Lamp-9137
id asha >/dev/null 2>&1 || useradd -u 4242 -m asha
echo "asha:$pw" | chpasswd
install -m 644 "$root/distro/overlay/etc/pam.d/nexus-authd" /etc/pam.d/nexus-authd
state=/var/lib/nexus-authd-settings run=/run/nexus-authd-settings
rm -rf "$state" "$run" /run/nexus-authd.sock
"$bin/nexus-authd" --socket /run/nexus-authd.sock --state "$state" --run "$run" >"$out/authd.log" 2>&1 &
expect "the service" yes sh -c 'test -S /run/nexus-authd.sock && echo yes'

start_comp a
# Settings as that user, in the compositor of the test.
theirs=/tmp/settings-pin
rm -rf "$theirs"
mkdir -p "$theirs/config/nexus" "$theirs/data"
cp "$bin/nexus-settings" "$theirs/"
chown -R asha "$theirs"
chmod 755 "$theirs"
chmod o+rx "$XDG_RUNTIME_DIR" "$XDG_RUNTIME_DIR/$sock"
chmod o+w "$XDG_RUNTIME_DIR/$sock"
export NEXUS_SETTINGS_DEBUG=$theirs/debug.sock
as_asha() {
    setpriv --reuid=4242 --regid=4242 --clear-groups env HOME="$theirs" XDG_CONFIG_HOME="$theirs/config" \
        XDG_DATA_HOME="$theirs/data" XDG_STATE_HOME="$theirs/state" \
        WAYLAND_DISPLAY="$XDG_RUNTIME_DIR/$sock" XDG_RUNTIME_DIR="$theirs" "$theirs/nexus-settings" "$@"
}
as_asha --page signin >"$out/settings.log" 2>&1 &
app=$!
expect "offers a PIN" "Set up" st "r['pin']['value']"
# The row pressed, then each field and Tab, then Enter.
press_row() { at "$1"; expect "the sheet" true st 'a["sheet"] is not None'; sleep 0.3; }
fill() {
    local first=true
    for v in "$@"; do
        $first || key Tab
        first=false
        xdotool type --delay 20 "$v"
    done
    key Return
}
press_row pin
fill wrong-password $pin $pin
expect "a wrong password is said" "That password is not right." st '(a["sheet"] or {}).get("error")'
is "and nothing typed is kept" true 'all(f == "" for f in a["sheet"]["fields"])'
fill "$pw" $pin 135797531
expect "two PINs that differ" "The two PINs differ." st '(a["sheet"] or {}).get("error")'
key ctrl+a
key Escape
press_row pin
fill "$pw" $pin $pin
expect "the PIN is set" true st '"pin-at-start" in r'
authd_says() { # verb
    setpriv --reuid=4242 --regid=4242 --clear-groups python3 -I -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.connect("/run/nexus-authd.sock"); s.sendall(sys.argv[1].encode()+b"\0asha\0"); s.shutdown(socket.SHUT_WR)
print(s.recv(64).decode(), end="")' "${1:-status}"
}
expect "and the service has it" "set 0" authd_says
sleep 0.5
shot signin
at pin-at-start
expect "asks the password first" true st 'a["sheet"] is not None'
fill "$pw"
expect "PIN right after start-up" "set 1" authd_says
is "opening without Enter is on from the start" true 'r["pin-auto"]["value"] in (True, "true", "on")'
at pin-auto
expect "asks the password first" true st 'a["sheet"] is not None'
sleep 0.3
fill wrong-password
expect "not without it" "That password is not right." st '(a["sheet"] or {}).get("error")'
expect "still on" ok authd_says auto
fill "$pw"
expect "switched off" no authd_says auto
sleep 0.5
shot signin-auto-off
at pin-auto
expect "the sheet" true st 'a["sheet"] is not None'
sleep 0.3
fill "$pw"
expect "and on again" ok authd_says auto
# The second button is Remove.
is "Change and Remove" true '"Remove" in r["pin"]["value"]'
go_signin() { as_asha --page signin --row pin >>"$out/settings.log" 2>&1; expect "on the PIN row" pin st 'a["focus"]'; }
go_signin
key Right
key Return
expect "the sheet" true st 'a["sheet"] is not None'
sleep 0.3
fill "$pw"
expect "removed" none authd_says
pass "PIN: set, at start-up, without Enter and removed; the password asked each time"

as_asha --page account --row account-password >>"$out/settings.log" 2>&1
expect "on the password row" account-password st 'a["focus"]'
key Return
expect "the sheet" true st 'a["sheet"] is not None'
sleep 0.3
fill wrong-password "$pw2" "$pw2"
expect "passwd refuses a wrong password" true st '"not right" in ((a["sheet"] or {}).get("error") or "")'
fill "$pw" "$pw2" "$pw2"
checks() { printf '%s\0' "$1" | setpriv --reuid=4242 --regid=4242 --clear-groups /usr/sbin/unix_chkpwd asha nullok >/dev/null 2>&1 && echo yes || echo no; }
expect "and changes it: the new password works" yes checks "$pw2"
expect "the old one no more" no checks "$pw"
pass "password changed by passwd, the present one asked"

pkill -f "$theirs/nexus-settings" || true
wait "$app" 2>/dev/null || true
expect "the other window has gone" 0 nwin

# A finger, with the real fprintd and libfprint's made-up reader, on a system
# bus of our own. Enrolling asks polkit, so this part is as root.
if [[ -e /usr/libexec/fprintd ]]; then
    bus=/tmp/settings-finger-bus
    rm -rf "$bus"
    mkdir -m 755 "$bus"
    printf '<busconfig><type>system</type><listen>unix:path=%s</listen><auth>EXTERNAL</auth><policy context="default"><allow user="*"/><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>\n' \
        "$bus/socket" >"$out/bus.conf"
    export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$bus/socket" NEXUS_SETTINGS_DEBUG=$XDG_RUNTIME_DIR/settings.sock
    dbus-daemon --config-file="$out/bus.conf" --nofork >"$out/bus.log" 2>&1 &
    sleep 0.5
    /usr/lib/polkit-1/polkitd --no-debug >"$out/polkit.log" 2>&1 &
    reader="$XDG_RUNTIME_DIR/reader"
    rm -rf /var/lib/fprint/root
    FP_VIRTUAL_DEVICE="$reader" /usr/libexec/fprintd -t >"$out/fprintd.log" 2>&1 &
    sleep 1.5
    echo "root:$pw" | chpasswd
    start --page signin
    expect "offers a finger" "Set up" st "r['finger']['value']"
    # The pointer may lie there already; the new window must see it arrive.
    move 5 5
    at finger
    expect "asks the password first" true st 'a["sheet"] is not None'
    sleep 0.3
    fill wrong-password
    expect "no finger without it" "That password is not right." st '(a["sheet"] or {}).get("error")'
    [[ ! -e /var/lib/fprint/root ]] || fail "enrolled with a wrong password"
    fill "$pw"
    expect "waits for the finger" finger st '(a["sheet"] or {}).get("kind")'
    for _ in $(seq 40); do
        [[ $(st 'a["sheet"] is None') == true ]] && break
        python3 -I -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall(b"SCAN mine"); s.close()' "$reader" 2>/dev/null || true
        sleep 0.4
    done
    expect "saved" true st '"Remove all" in r["finger"]["value"]'
    go signin finger
    key Right
    key Return
    expect "the sheet" true st 'a["sheet"] is not None'
    sleep 0.3
    fill "$pw"
    expect "removed" "Set up" st "r['finger']['value']"
    pass "fingerprint: saved and removed, the password asked first"
else
    echo "SKIP [$name]: fingerprint, no fprintd here"
fi

! grep -rnE "$pin|$pw|$pw2" "$out"/*.log "$theirs/config" "$theirs/data" "$theirs/state" 2>/dev/null || fail "a PIN or password was written down"
! grep -q panicked "$out/settings.log" || fail "a panic was logged"
quit
stop_comp
