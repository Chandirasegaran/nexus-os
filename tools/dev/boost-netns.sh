#!/usr/bin/env bash
# Network boost on a real kernel, in network namespaces: two lines of 50 and
# 30 Mbit/s to a server with 20 addresses.
#
#   It needs root with CAP_SYS_ADMIN and CAP_NET_ADMIN, which the
#   build containers do not have. Run it in a throwaway virtual machine (or a
#   container started for it) with python3-dbusmock, iproute2 and dbus, after
#   `cargo build --release -p nexus-system`:
# (tools/dev/boost-vm.py does this in a virtual machine of the live ISO; the
# results are in docs/network-boost.md.)
#
#     NEXUS_BOOST_THROWAWAY=1 tools/dev/boost-netns.sh
#
# It makes namespaces nxb-*, and removes them when it ends. The real root
# helper runs inside nxb-client against a fake NetworkManager and polkit.
set -euo pipefail
[[ ${NEXUS_BOOST_THROWAWAY:-} == 1 && $(id -u) == 0 ]] || {
    echo "only as root in a throwaway machine: set NEXUS_BOOST_THROWAWAY=1"
    exit 2
}
root="$(cd "$(dirname "$0")/../.." && pwd)"
bin="${CARGO_TARGET_DIR:-$root/target}/release"
work="$(mktemp -d)"
fail() { echo "FAIL: $*"; exit 1; }
cleanup() {
    kill $(jobs -p) 2>/dev/null || true
    for n in client r1 r2 server; do ip netns del "nxb-$n" 2>/dev/null || true; done
    rm -rf "$work"
}
trap cleanup EXIT
in_() { local n=$1; shift; ip netns exec "nxb-$n" "$@"; }

for n in client r1 r2 server; do ip netns add "nxb-$n"; in_ $n ip link set lo up; done
line() { # number router rate client-interface
    ip link add "$4" netns nxb-client type veth peer name c netns "nxb-$2"
    ip link add s netns "nxb-$2" type veth peer name "r$1" netns nxb-server
    in_ client ip addr add "192.168.$1.50/24" dev "$4"
    in_ client ip link set "$4" up
    in_ "$2" ip addr add "192.168.$1.1/24" dev c
    in_ "$2" ip addr add "10.20.$1.1/24" dev s
    in_ server ip addr add "10.20.$1.2/24" dev "r$1"
    in_ "$2" ip link set c up
    in_ "$2" ip link set s up
    in_ server ip link set "r$1" up
    in_ "$2" sysctl -qw net.ipv4.ip_forward=1
    in_ "$2" ip route add default via "10.20.$1.2"
    in_ server ip route add "192.168.$1.0/24" via "10.20.$1.1"
    in_ "$2" tc qdisc add dev c root tbf rate "$3" burst 32k latency 200ms
}
line 1 r1 50mbit eth0
line 2 r2 30mbit wl0
in_ client ip route add default via 192.168.1.1 dev eth0 metric 100
in_ client ip route add default via 192.168.2.1 dev wl0 metric 600
for i in $(seq 20); do in_ server ip addr add "203.0.113.$i/32" dev lo; done
head -c 8000000 /dev/urandom >"$work/file"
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
boost() { python3 -B "$root/tools/dev/smoke/boost-mocks.py" "$@"; }
python3 -B - <<'PY'
import dbus
o = dbus.SystemBus().get_object("org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager")
m = dbus.Interface(o, "org.freedesktop.DBus.Mock")
m.AddEthernetDevice("eth0", "eth0", 20)
m.AddWiFiDevice("wl0", "wl0", 30)
PY
boost polkit yes
boost lines eth0 wl0
mkdir -p /run/nexus-system
in_ client "$bin/nexus-system-helper" &
helper=$!
sleep 1
ask() {
    dbus-send --system --print-reply --dest=org.nexusos.System1 /org/nexusos/System1 \
        org.nexusos.System1.SetBoost "boolean:$1" >/dev/null
}
snapshot() { in_ client ip -4 rule show; in_ client ip -4 route show table all | grep -v 'table local' | sort; }
# 20 downloads at once, each from its own address; prints Mbit/s of all together.
speed() {
    local from start pids=() i
    start=$(date +%s.%N)
    for i in $(seq 20); do
        in_ client curl -sf -m 120 -o /dev/null "http://203.0.113.$i/file" &
        pids+=($!)
    done
    for i in "${pids[@]}"; do wait "$i" || return 1; done
    awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.0f", 160 * 8 / (b - a) }'
}

# Bytes each router has sent towards the client since it was made.
sent() { in_ "$1" tc -s qdisc show dev c | awk '/Sent/ { print $2; exit }'; }
shares() { # command...: what each line carried while it ran
    local a b
    a=$(sent r1) b=$(sent r2)
    "$@" >"$work/out"
    echo "$(cat "$work/out") Mbit/s, $((($(sent r1) - a) / 1000000)) MB on line 1, $((($(sent r2) - b) / 1000000)) MB on line 2"
}
snapshot >"$work/before"
told=$(shares speed)
echo "without Boost: $told"
before=${told%% *}
ask true
told=$(shares speed)
echo "with Boost: $told"
after=${told%% *}
echo "addresses by line, as the kernel routes them:"
for i in $(seq 20); do in_ client ip -4 route get "203.0.113.$i" | grep -o 'dev [a-z0-9]*' | head -1; done | sort | uniq -c
echo "20 downloads: $before Mbit/s before, $after Mbit/s with Boost (lines: 50 + 30)"
# A missed figure is told and fails the run, but the rest is still tried.
missed=0
((after >= 64)) || { echo "FAIL: under 80% of the two lines (the plan's figure)"; missed=1; }

# Switched off in the middle: everything running must finish.
(speed >/dev/null) &
running=$!
sleep 3
ask false
wait $running || fail "switching off broke a download"
echo "PASS: 20 running downloads finished after Boost was switched off"
pass_off=$(speed)
echo "after switching off: $pass_off Mbit/s"

# A line drops in the middle: new downloads keep working.
ask true
in_ r2 ip link set c down
boost set wifi State 30
sleep 4
speed >/dev/null || fail "new downloads failed after a line dropped"
echo "PASS: new downloads work after line 2 dropped"
in_ r2 ip link set c up
in_ client ip route replace default via 192.168.2.1 dev wl0 metric 600
boost set wifi State 100

# No internet, and metered: refused.
boost set wifi Ip4Connectivity 3
ask true 2>/dev/null && fail "used a line without internet"
boost set wifi Ip4Connectivity 4
boost set wifi Metered 1
ask true 2>/dev/null && fail "used a metered line"
boost set wifi Metered 2
echo "PASS: refused with a line without internet, and with a metered line"

# The helper killed while on: clean puts everything back.
ask true
kill -9 $helper
in_ client "$bin/nexus-system-helper" clean || true
snapshot >"$work/after"
diff "$work/before" "$work/after" || fail "not as it was before"
echo "PASS: after a killed helper and clean, rules and routes are as before"
((missed == 0)) || exit 1
echo "ALL: network boost on a real kernel"
