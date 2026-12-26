# What the lockpin scenarios share: the accounts, the service and the helpers.
# Source after lib.sh.
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }

# Test values for this container's own throw-away accounts.
pw=nx-both-test pin=2468
echo "root:$pw" | chpasswd
install -m 644 "${CARGO_TARGET_DIR:-$root/target}/release/libpam_nexus_pin.so" /usr/lib/x86_64-linux-gnu/security/pam_nexus_pin.so
for f in nexus-lock nexus-authd; do install -m 644 "$root/distro/overlay/etc/pam.d/$f" "/etc/pam.d/$f"; done
export USER=root
rm -rf /var/lib/nexus-authd-test /run/nexus-authd-test
daemon() {
    # A socket left by a service that is gone would pass for this one's.
    rm -f /run/nexus-authd.sock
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

