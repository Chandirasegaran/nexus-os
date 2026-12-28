#!/usr/bin/env bash
# Network boost on a real kernel, in network namespaces: two lines of 50 and
# 30 Mbit/s to a server with 20 addresses. Then both at 50, a line that stops
# answering without going down, and a metered one. It needs nft besides
# iproute2. Takes about four minutes.
#
#   It needs root with CAP_SYS_ADMIN and CAP_NET_ADMIN. It has run, on 26
#   December 2026, on kernel 7.3 in a container with a network of its own
#   (--network none, NET_ADMIN, SYS_ADMIN, apparmor, seccomp and systempaths
#   unconfined), after `cargo build --release -p nexus-system`; the results are
#   in docs/network-boost.md. tools/dev/boost-vm.py runs it in a virtual
#   machine of the live ISO. Never run it outside something thrown away:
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
in_() { local n=$1; shift; nsenter --net="/run/netns/nxb-$n" "$@"; }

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
head -c 4000000 /dev/urandom >"$work/file"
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
# The Wi-Fi line's UUID in boost-mocks.py.
WIFI=bbbbbbbb-0000-0000-0000-000000000002
# A packet that arrives with the other line's address has left by the wrong one.
for r in 1 2; do
    in_ r$r nft -f - <<NFT
table ip nxb { chain wrong { type filter hook prerouting priority 0; ip saddr 192.168.$((3 - r)).0/24 counter; }; }
NFT
done
wrong() { for r in 1 2; do in_ r$r nft list chain ip nxb wrong; done | awk '/counter/ { for (i = 1; i < NF; i++) if ($i == "packets") n += $(i + 1); seen++ } END { print seen == 2 ? n + 0 : "no filter" }'; }
policy() { in_ client cat /proc/sys/net/ipv4/fib_multipath_hash_policy; }
mkdir -p /run/nexus-system
# Not through in_: $! has to be the helper itself, or a kill misses it. And
# `ip netns exec`, which gives it the /sys of its namespace: it counts what
# the lines receive there.
start_helper() {
    ip netns exec nxb-client "$bin/nexus-system-helper" &
    helper=$!
}
die() {
    [[ $(cat "/proc/$helper/comm") == nexus-system-he* ]] || fail "that is not the helper"
    kill -9 $helper
    wait $helper 2>/dev/null || true
}
start_helper
sleep 1
ask() { # true|false [UUIDs to leave out]
    dbus-send --system --print-reply --dest=org.nexusos.System1 /org/nexusos/System1 \
        org.nexusos.System1.SetBoost "boolean:$1" "array:string:${2:-}" >/dev/null
}
ask_allowing() { # UUIDs of the metered connections allowed
    dbus-send --system --print-reply --dest=org.nexusos.System1 /org/nexusos/System1 \
        org.nexusos.System1.SetBoostAllowing boolean:true array:string: "array:string:${1:-}" >/dev/null
}
# The weight of each line that takes new connections.
weights() {
    in_ client ip -4 route show table 21000 | awk '/nexthop/ { for (i = 1; i < NF; i++) { if ($i == "dev") d = $(i + 1); if ($i == "weight") w = $(i + 1) } printf "%s%s %s", sep, d, w; sep = ", " }'
}
snapshot() { policy; in_ client ip -4 rule show; in_ client ip -4 route show table all | grep -v 'table local' | sort; }
# 20 downloads at once, each from its own address; prints Mbit/s of all together.
speed() { # [address for all of them]
    local from start pids=() i
    start=$(date +%s.%N)
    for i in $(seq 20); do
        in_ client curl -sf -m "${most:-120}" -o /dev/null "http://${1:-203.0.113.$i}/file" &
        pids+=($!)
    done
    for i in "${pids[@]}"; do wait "$i" || return 1; done
    awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.0f", 80 * 8 / (b - a) }'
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
found=$(policy)
told=$(shares speed)
echo "without Boost, 20 addresses: $told"
before=${told%% *}
told=$(shares speed 203.0.113.1)
echo "without Boost, one server:   $told"
ask true
[[ $(policy) == 1 ]] || fail "connections are not shared one by one"
told=$(shares speed)
echo "with Boost, 20 addresses:    $told"
after=${told%% *}
for round in 1 2 3; do
    a=$(sent r1) b=$(sent r2)
    one=$(speed 203.0.113.1)
    a=$((($(sent r1) - a) / 1000000)) b=$((($(sent r2) - b) / 1000000))
    echo "with Boost, one server:      $one Mbit/s, $a MB on line 1, $b MB on line 2"
    ((a > 8 && b > 8)) || fail "downloads from one server stayed on one line"
done
echo "PASS: downloads from one server spread over both lines"
# A missed figure is told and fails the run, but the rest is still tried.
missed=0
((after >= 64)) || { echo "FAIL: under 80% of the two lines (the plan's figure), nothing learned yet"; missed=1; }

# The lines have carried something now. Idle for a moment before each batch, so
# that the weights printed are the ones its connections are shared by.
for batch in 1 2 3 4 5; do
    sleep 7
    set_to=$(weights)
    told=$(shares speed)
    echo "batch $batch, weights $set_to: $told"
    ((${told%% *} >= 64)) || { echo "FAIL: batch $batch under 80% of the two lines"; missed=1; }
done

# Both lines at 50: about equal weights.
in_ r2 tc qdisc change dev c root tbf rate 50mbit burst 32k latency 200ms
for batch in 1 2 3; do speed >/dev/null; sleep 1; done
sleep 7
set_to=$(weights)
echo "both lines 50 Mbit/s, weights $set_to: $(shares speed)"
awk -F'[ ,]+' '{ exit !(NF == 4 && $2 >= 12 && $4 >= 12) }' <<<"$set_to" || fail "equal lines, unequal weights: $set_to"
echo "PASS: two equal lines get about equal weights"
in_ r2 tc qdisc change dev c root tbf rate 30mbit burst 32k latency 200ms

# One line left out by its switch: it carries nothing.
ask true $WIFI
told=$(shares speed 203.0.113.1)
echo "Wi-Fi switched off:          $told"
[[ $told == *" 0 MB on line 2" ]] || fail "a line switched off was used"
[[ $(policy) == "$found" ]] || fail "one line left, the setting stayed changed"
echo "PASS: a connection left out by its switch is not used"

# Off and on again during downloads: everything running finishes.
ask true
a=$(sent r1) b=$(sent r2)
(speed 203.0.113.1 >"$work/toggled") &
running=$!
sleep 3
ask true $WIFI
sleep 3
ask true
wait $running || fail "switching a line off and on broke a download"
echo "switched off and on during downloads: $(cat "$work/toggled") Mbit/s, $((($(sent r1) - a) / 1000000)) MB on line 1, $((($(sent r2) - b) / 1000000)) MB on line 2"
echo "PASS: running downloads finished while a line was switched off and on"

# A connection made to this computer on the second line is answered on it.
in_ client python3 -m http.server 8080 -d "$work" >/dev/null 2>&1 &
listening=$!
# Python looks up its own name before it listens, which takes a while here.
for _ in $(seq 100); do [[ -n $(in_ client ss -ltnH sport = :8080) ]] && break; sleep 0.2; done
for i in $(seq 10); do in_ server curl -sf -m 30 -o /dev/null http://192.168.2.50:8080/bus.conf || fail "no answer on line 2"; done
kill $listening
echo "PASS: a connection made to line 2's address is answered"

# Switched off in the middle: everything running must finish.
(speed >/dev/null) &
running=$!
sleep 3
ask false
[[ $(policy) == "$found" ]] || fail "the setting was not put back when switched off"
wait $running || fail "switching off broke a download"
echo "PASS: 20 running downloads finished after Boost was switched off"
pass_off=$(speed)
echo "after switching off: $pass_off Mbit/s"

[[ $(wrong) == 0 ]] || fail "$(wrong) packets left by the wrong line"
echo "PASS: no packet left by the wrong line, so no open connection moved"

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

# A line stops answering while it stays up: its router passes nothing on, and
# NetworkManager still says all is well. Line 2 first, then line 1, which has
# the usual default route.
silent() { # router line-that-stays line-that-is-silent
    ask false
    ask true
    speed >/dev/null || fail "downloads failed before line $3 was silenced"
    in_ "$1" nft add chain ip nxb silent '{ type filter hook forward priority 0; policy drop; }'
    # Somebody uses the computer meanwhile: these are what shows the silence.
    (most=25 speed >/dev/null 2>&1) &
    running=$!
    sleep 15
    # With one line left `ip` prints it as a plain route, without a weight.
    echo "line $3 silent for 15 s, table 21000: $(in_ client ip -4 route show table 21000)"
    told=$(most=30 shares speed) || fail "new downloads failed with line $3 silent"
    [[ -n $(cat "$work/out") ]] || fail "new downloads failed with line $3 silent"
    echo "with line $3 silent: $told"
    [[ $(in_ client ip -4 route show table 21000) == *"dev $2 "* && $(in_ client ip -4 route show table 21000) != *nexthop* ]] ||
        fail "the silent line still takes new ones: $(in_ client ip -4 route show table 21000)"
    in_ client ip -4 rule show | grep -q "from 192.168.$3.50 lookup" || fail "the silent line lost its rule"
    wait $running || true
    in_ "$1" nft delete chain ip nxb silent
}
silent r2 eth0 2
echo "PASS: with line 2 silent, new downloads all went over line 1"
silent r1 wl0 1
echo "PASS: with line 1 silent, new downloads all went over line 2"
[[ $(wrong) == 0 ]] || fail "$(wrong) packets left by the wrong line"
ask false

# No internet: refused. Metered: left out until the person allows it.
boost set wifi Ip4Connectivity 3
ask true 2>/dev/null && fail "used a line without internet"
boost set wifi Ip4Connectivity 4
boost set wifi Metered 1
ask true || fail "Boost did not go on with a metered line there"
told=$(shares speed 203.0.113.1)
[[ $told == *" 0 MB on line 2" ]] || fail "a metered line was used unasked: $told"
ask_allowing $WIFI
told=$(shares speed 203.0.113.1)
echo "metered line allowed: $told"
[[ $told != *" 0 MB on line 2" ]] || fail "an allowed metered line was not used"
ask true
told=$(shares speed 203.0.113.1)
[[ $told == *" 0 MB on line 2" ]] || fail "the old method used a metered line: $told"
ask false
boost set wifi Metered 2
echo "PASS: a line without internet is refused, a metered one is used only when allowed"

# The helper killed while on: clean puts everything back.
ask true
[[ $(policy) == 1 ]] || fail "not sharing by connection"
die
in_ client "$bin/nexus-system-helper" clean || true
snapshot >"$work/after"
diff "$work/before" "$work/after" || fail "not as it was before"
echo "PASS: after a killed helper and clean, the setting, rules and routes are as before"
in_ client sysctl -qw net.ipv4.fib_multipath_hash_policy=2
start_helper
sleep 1
ask true
[[ $(policy) == 1 ]] || fail "not sharing by connection"
die
start_helper
sleep 2
[[ $(policy) == 2 ]] || fail "the next helper did not put back the value found: $(policy)"
echo "PASS: a new helper after a killed one puts the value found back"
((missed == 0)) || exit 1
echo "ALL: network boost on a real kernel"
