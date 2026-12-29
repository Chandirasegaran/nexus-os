#!/usr/bin/env bash
# Network boost over three virtual Ethernet lines of 10 Mbit/s each, switched
# on one by one, with the speed measured each time. Closed off from any real
# network, so the speed of the computer's own connection plays no part.
#   Like boost-netns.sh it needs root and a container or machine that is thrown
#   away, after `cargo build --release -p nexus-system`. Takes about a minute.
set -euo pipefail
[[ ${NEXUS_BOOST_THROWAWAY:-} == 1 && $EUID == 0 ]] || {
    echo "only as root in a throwaway machine: set NEXUS_BOOST_THROWAWAY=1"
    exit 2
}
root="$(cd "$(dirname "$0")/../.." && pwd)"
bin="${CARGO_TARGET_DIR:-$root/target}/release"
work="$(mktemp -d)"
fail() { echo "FAIL: $*"; exit 1; }
cleanup() {
    kill $(jobs -p) 2>/dev/null || true
    for n in client r1 r2 r3 server; do ip netns del "nxb-$n" 2>/dev/null || true; done
    rm -rf "$work"
}
trap cleanup EXIT
in_() { local n=$1; shift; nsenter --net="/run/netns/nxb-$n" "$@"; }

for n in client r1 r2 r3 server; do ip netns add "nxb-$n"; in_ $n ip link set lo up; done
line() { # number client-interface
    local r="r$1"
    ip link add "$2" netns nxb-client type veth peer name c netns "nxb-$r"
    ip link add s netns "nxb-$r" type veth peer name "$r" netns nxb-server
    in_ client ip addr add "192.168.$1.50/24" dev "$2"
    in_ client ip link set "$2" up
    in_ "$r" ip addr add "192.168.$1.1/24" dev c
    in_ "$r" ip addr add "10.20.$1.1/24" dev s
    in_ server ip addr add "10.20.$1.2/24" dev "$r"
    in_ "$r" ip link set c up
    in_ "$r" ip link set s up
    in_ server ip link set "$r" up
    in_ "$r" sysctl -qw net.ipv4.ip_forward=1
    in_ "$r" ip route add default via "10.20.$1.2"
    in_ server ip route add "192.168.$1.0/24" via "10.20.$1.1"
    in_ "$r" tc qdisc add dev c root tbf rate 10mbit burst 16k latency 200ms
    in_ client ip route add default via "192.168.$1.1" dev "$2" metric "$1"00
}
line 1 eth0
line 2 eth1
line 3 usb0
for i in $(seq 40); do in_ server ip addr add "203.0.113.$i/32" dev lo; done
head -c 500000 /dev/urandom >"$work/file"
head -c 6000000 /dev/urandom >"$work/big"
in_ server python3 -m http.server 80 -d "$work" >/dev/null 2>&1 &

cat >"$work/bus.conf" <<CONF
<busconfig><type>session</type><listen>unix:path=$work/bus</listen>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
dbus-daemon --config-file "$work/bus.conf" --nofork &
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$work/bus"
sleep 1
python3 -m dbusmock --system --template networkmanager >/dev/null 2>&1 &
python3 -m dbusmock --system --template polkitd >/dev/null 2>&1 &
sleep 2
mock() { python3 -B "$root/tools/dev/smoke/boost-mocks.py" "$@"; }
python3 -B - <<'PY'
import dbus
o = dbus.SystemBus().get_object("org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager")
m = dbus.Interface(o, "org.freedesktop.DBus.Mock")
m.AddEthernetDevice("eth0", "eth0", 100)
m.AddWiFiDevice("eth1", "eth1", 100)
PY
mock polkit yes
mock lines eth0 eth1
# The third line is a metered phone: allowed below, or it would be left out.
mock phone
SECOND=bbbbbbbb-0000-0000-0000-000000000002
THIRD=cccccccc-0000-0000-0000-000000000003
mkdir -p /run/nexus-system
# `ip netns exec` gives it the /sys of its namespace: it counts what the lines
# receive there.
ip netns exec nxb-client "$bin/nexus-system-helper" &
sleep 1
ask() { # true|false [UUIDs to leave out, with commas]
    dbus-send --system --print-reply --dest=org.nexusos.System1 /org/nexusos/System1 \
        org.nexusos.System1.SetBoostAllowing "boolean:$1" "array:string:${2:-}" "array:string:$THIRD" >/dev/null
}
sent() { in_ "r$1" tc -s qdisc show dev c | awk '/Sent/ { print $2; exit }'; }

# Forty downloads kept going, as a browser or an update does; what came in over
# each line in ten seconds, in Mbit/s.
measure() {
    local i pids=() a1 a2 a3
    for i in $(seq 40); do
        nsenter --net=/run/netns/nxb-client bash -c "trap 'kill \$!; exit' TERM; while :; do curl -sf -m 60 -o /dev/null http://203.0.113.$i/file & wait \$!; done" &
        pids+=($!)
    done
    sleep 3
    a1=$(sent 1) a2=$(sent 2) a3=$(sent 3)
    sleep 10
    a1=$((($(sent 1) - a1) * 8 / 1000000)) a2=$((($(sent 2) - a2) * 8 / 1000000)) a3=$((($(sent 3) - a3) * 8 / 1000000))
    kill "${pids[@]}" 2>/dev/null
    wait "${pids[@]}" 2>/dev/null || true
    all=$(awk -v s=$((a1 + a2 + a3)) 'BEGIN { printf "%.1f", s / 10 }')
    echo "$1: $all Mbit/s together   (line 1: $((a1 / 10)), line 2: $((a2 / 10)), line 3: $((a3 / 10)))"
    sleep 2
}
least() { awk -v a="$all" -v b="$1" 'BEGIN { exit !(a >= b) }' || fail "under $1 Mbit/s"; }
most() { awk -v a="$all" -v b="$1" 'BEGIN { exit !(a <= b) }' || fail "over $1 Mbit/s: the lines are not held to 10"; }

echo "three lines, 10 Mbit/s each"
measure "Boost off      "; most 11
ask true "$SECOND,$THIRD"
measure "line 1 only    "; most 11
ask true "$THIRD"
measure "lines 1 and 2  "; least 16; most 22
ask true
measure "lines 1, 2, 3  "; least 24; most 33
one=$(in_ client curl -sf -m 60 -o /dev/null -w '%{speed_download}' http://203.0.113.1/big)
echo "one single file, all lines on: $(awk -v s="$one" 'BEGIN { printf "%.1f", s * 8 / 1000000 }') Mbit/s"
ask false
measure "Boost off again"; most 11
echo "ALL: three lines, one by one"
