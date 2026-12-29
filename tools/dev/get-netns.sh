#!/usr/bin/env bash
# One large download over two lines on a real kernel, in network namespaces:
# 50 and 30 Mbit/s to a server, the real root helper (Network boost) and the
# real nexus-get with Debian's curl. Five runs, then a line pulled in the
# middle, a line silently dead in the middle, and Boost off. About five minutes.
#
#   It needs root with CAP_SYS_ADMIN and CAP_NET_ADMIN, iproute2, nftables and
#   python3-dbusmock, after `cargo build --release -p nexus-system -p nexus-get`.
#   Never run it outside something thrown away:
#
#     NEXUS_BOOST_THROWAWAY=1 tools/dev/get-netns.sh
#
# It makes namespaces nxg-*, and removes them when it ends.
set -euo pipefail
[[ ${NEXUS_BOOST_THROWAWAY:-} == 1 && $(id -u) == 0 ]] || {
    echo "only as root in a throwaway machine: set NEXUS_BOOST_THROWAWAY=1"
    exit 2
}
root="$(cd "$(dirname "$0")/../.." && pwd)"
bin="${CARGO_TARGET_DIR:-$root/target}/release"
work="$(mktemp -d)"
missed=0
fail() { echo "FAIL: $*"; exit 1; }
miss() { echo "FAIL: $*"; missed=1; }
cleanup() {
    kill $(jobs -p) 2>/dev/null || true
    for n in client r1 r2 server; do ip netns del "nxg-$n" 2>/dev/null || true; done
    rm -rf "$work"
}
trap cleanup EXIT
in_() { local n=$1; shift; nsenter --net="/run/netns/nxg-$n" "$@"; }

for n in client r1 r2 server; do ip netns add "nxg-$n"; in_ $n ip link set lo up; done
line() { # number router rate client-interface
    ip link add "$4" netns nxg-client type veth peer name c netns "nxg-$2"
    ip link add s netns "nxg-$2" type veth peer name "r$1" netns nxg-server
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
in_ server ip addr add 203.0.113.1/32 dev lo
mkdir "$work/www"
size=120000000
head -c $size /dev/urandom >"$work/www/file"
sum=$(sha256sum <"$work/www/file")
nsenter --net=/run/netns/nxg-server python3 -I -B "$root/tools/dev/smoke/get-server.py" "$work/www" 80 --host 203.0.113.1 >"$work/server.log" 2>&1 &

cat >"$work/bus.conf" <<CONF
<busconfig><type>session</type><listen>unix:path=$work/bus</listen>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
dbus-daemon --config-file "$work/bus.conf" --nofork &
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$work/bus"
# The test server is reached directly.
unset http_proxy https_proxy HTTPS_PROXY all_proxy ALL_PROXY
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
ip netns exec nxg-client "$bin/nexus-system-helper" &
sleep 1
ask() { # true|false
    dbus-send --system --print-reply --dest=org.nexusos.System1 /org/nexusos/System1 \
        org.nexusos.System1.SetBoost "boolean:$1" "array:string:" >/dev/null
}
# Bytes each router has sent towards the client since it was made.
sent() { in_ "$1" tc -s qdisc show dev c | awk '/Sent/ { print $2; exit }'; }
# Download the file; sets $seconds, $mbit, $mb1, $mb2 and $same.
get() {
    local a b start
    rm -rf "$work/got"
    mkdir "$work/got"
    a=$(sent r1) b=$(sent r2)
    start=$(date +%s.%N)
    "$@"
    seconds=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')
    mbit=$(awk -v s="$seconds" -v n=$size 'BEGIN { printf "%.0f", n * 8 / s / 1e6 }')
    mb1=$((($(sent r1) - a) / 1000000)) mb2=$((($(sent r2) - b) / 1000000))
    same="DIFFERS"
    [[ -f $work/got/file && $(sha256sum <"$work/got/file") == "$sum" ]] && same="same"
    [[ $(ls "$work/got" | tr '\n' ' ') == "file " ]] || same="$same, left: $(ls "$work/got" | tr '\n' ' ')"
}
# In the background, so that something can happen in the middle.
fetch() { nsenter --net=/run/netns/nxg-client "$bin/nexus-get" http://203.0.113.1/file -o "$work/got" 2>"$work/get.log" >/dev/null; }
told() { echo "$1: $seconds s, $mbit Mbit/s, $mb1 MB on line 1, $mb2 MB on line 2, file $same"; }

get fetch || fail "download without Boost: $(cat "$work/get.log")"
told "Boost off"
[[ $same == same ]] || fail "Boost off: wrong file"
((mb2 < 2)) || miss "Boost off, yet line 2 carried $mb2 MB"

ask true
sleep 2
for run in 1 2 3 4 5; do
    get fetch || miss "run $run did not finish: $(cat "$work/get.log")"
    told "run $run"
    [[ $same == same ]] || miss "run $run: wrong file"
    ((mbit >= 68)) || miss "run $run under 68 Mbit/s (85 % of both lines)"
    sleep 3
done

# Line 2 is pulled after 4 s, and NetworkManager says so.
pulled() {
    fetch &
    local running=$!
    sleep 4
    in_ r2 ip link set c down
    boost set wifi State 30
    wait $running
}
get pulled || miss "line pulled: did not finish: $(cat "$work/get.log")"
told "line 2 pulled after 4 s"
[[ $same == same ]] || miss "line pulled: wrong file"
in_ r2 ip link set c up
in_ client ip route replace default via 192.168.2.1 dev wl0 metric 600
boost set wifi State 100
ask false
ask true
sleep 3

# Line 2 passes nothing on after 4 s, and nobody says so.
silent() {
    fetch &
    local running=$!
    sleep 4
    in_ r2 nft add table ip nxg
    in_ r2 nft add chain ip nxg silent '{ type filter hook forward priority 0; policy drop; }'
    wait $running
}
get silent || miss "line silent: did not finish: $(cat "$work/get.log")"
told "line 2 silently dead after 4 s"
[[ $same == same ]] || miss "line silent: wrong file"
in_ r2 nft delete table ip nxg

((missed == 0)) || exit 1
echo "ALL: one download over two lines"
