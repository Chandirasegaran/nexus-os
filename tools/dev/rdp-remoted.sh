# For tools/dev/smoke/remote-desktop*.sh, after lib.sh: the real window manager,
# nexus-remoted and root helper, with stand-ins for polkit, NetworkManager and
# nft. It writes in /usr and /var, so only in a throw-away container.
# shellcheck shell=bash
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }
for p in nexus-remoted nexus-remote-drive nexus-system-helper nexus-lock; do
    [[ -x $bin/$p ]] || { echo "SKIP [$name]: $p is not built"; exit 0; }
done

pw=nx-lock-test
echo "root:$pw" | chpasswd
install -m 644 "$root/distro/overlay/etc/pam.d/nexus-lock" /etc/pam.d/nexus-lock
export USER=root

rdp_user=nexus rdp_password=remote-test-pass-1
uuid=11111111-2222-3333-4444-555555555555
deny=$XDG_RUNTIME_DIR/deny
typed=$XDG_RUNTIME_DIR/typed

: >/tmp/remote-nft
[[ ! -e /var/lib/nexus/remote ]] || mv /var/lib/nexus/remote "$XDG_RUNTIME_DIR/old-remote"
install -m 755 "$bin/nexus-remoted" /usr/libexec/nexus-remoted
install -m 755 "$root/tools/dev/smoke/remote-nft.py" /usr/sbin/nft
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system-bus"
# The helper leaves when idle; the bus starts it again, as on a real system.
mkdir -p "$XDG_RUNTIME_DIR/dbus-1/services"
printf '[D-BUS Service]\nName=org.nexusos.System1\nExec=/bin/sh -c "exec %s >>%s 2>&1"\n' \
    "$bin/nexus-system-helper" "$out/helper.log" >"$XDG_RUNTIME_DIR/dbus-1/services/org.nexusos.System1.service"
dbus-daemon --session --nofork --address="$DBUS_SYSTEM_BUS_ADDRESS" >"$out/system-bus.log" 2>&1 &
for _ in $(seq 100); do [[ -S $XDG_RUNTIME_DIR/system-bus ]] && break; sleep 0.1; done
python3 -I "$root/tools/dev/smoke/remote-mocks.py" "$deny" >"$out/mocks.log" 2>&1 &
wait_for "$out/mocks.log" ready

helper() { # method [argument...]
    local method=$1
    shift
    dbus-send --bus="$DBUS_SYSTEM_BUS_ADDRESS" --print-reply --dest=org.nexusos.System1 \
        /org/nexusos/System1 "org.nexusos.System1.$method" "$@"
}
hash_of() { printf %s "$1" | iconv -f UTF-8 -t UTF-16LE | openssl dgst -md4 -provider legacy | awk '{print $NF}'; }
ipc() { # request: one line to the window manager
    python3 -c 'import os,socket,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_SOCKET"]); s.sendall((sys.argv[1]+"\n").encode())
print(s.makefile().readline().strip())' "$1"
}
listening() { (exec 3<>/dev/tcp/127.0.0.1/3389) 2>/dev/null; }
wait_port() { # open|closed
    for _ in $(seq 100); do
        if listening; then [[ $1 == open ]] && return; else [[ $1 == closed ]] && return; fi
        sleep 0.1
    done
    fail "the port is not $1: $(tail -n 5 "$log")"
}
rule() { grep -c 'iifname "testnet0".*dport 3389.*nexus_remote' /tmp/remote-nft || true; }

start_remote_comp() {
    start_comp "" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0 \
        NEXUS_REMOTED=/usr/libexec/nexus-remoted NEXUS_REMOTE_ON_FILE=/var/lib/nexus/remote/0.on
}
switch_on() {
    helper RemoteSet "string:$rdp_user" "string:$(hash_of "$rdp_password")" >/dev/null || fail "cannot switch on"
    helper RemoteNetwork "string:$uuid" boolean:true >/dev/null || fail "cannot mark the network"
    ipc '{"cmd":"remote-start"}' >/dev/null
    wait_port open
}

# Our client: drive_start NAME PASSWORD [FINGERPRINT], then drive NAME command...
declare -A drive_fd
drive_start() {
    local pipe=$XDG_RUNTIME_DIR/$1.pipe fd
    mkfifo "$pipe"
    exec {fd}<>"$pipe"
    drive_fd[$1]=$fd
    env NX_RDP_HOST=127.0.0.1 NX_RDP_USER=$rdp_user NX_RDP_PASSWORD="$2" \
        NX_RDP_COMMANDS="$pipe" ${3:+NX_RDP_TRUST=$3} \
        "$bin/nexus-remote-drive" engine::live_test::driven --exact --ignored --nocapture -q \
        --test-threads=1 >"$out/$1.log" 2>&1 &
}
drive() { local n=$1; shift; echo "$*" >&"${drive_fd[$n]}"; }
# The fingerprint Settings shows.
fingerprint() { cat "$XDG_CONFIG_HOME/nexusos/remote/fingerprint"; }
# FreeRDP on a display of its own.
free_display() { # [width x height]
    exec 8>"$XDG_RUNTIME_DIR/viewerfd"
    Xvfb -noreset -displayfd 8 -screen 0 "${1:-1280x800}x24" >"$out/xvfb2.log" 2>&1 &
    for _ in $(seq 100); do [[ -s $XDG_RUNTIME_DIR/viewerfd ]] && break; sleep 0.1; done
    viewer=":$(head -n 1 "$XDG_RUNTIME_DIR/viewerfd")"
}
freerdp() { # log name, then arguments
    local log_name=$1
    shift
    env DISPLAY="$viewer" timeout 60 xfreerdp3 /v:127.0.0.1 /u:$rdp_user /cert:ignore "$@" \
        >"$out/$log_name.log" 2>&1
}
