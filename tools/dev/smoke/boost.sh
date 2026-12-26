#!/usr/bin/env bash
# Network boost: the tile, its page and the real root helper, against a fake
# NetworkManager, polkit and `ip`. What the kernel then does with the rules is
# not tested here (tools/dev/boost-netns.sh does that, with the needed rights).
source "$(dirname "$0")/lib.sh"
if [[ ! -f /.dockerenv || $(id -u) != 0 ]]; then
    echo "SKIP [$name]: it replaces /usr/sbin/ip, which only a throwaway container allows"
    exit 0
fi
if ! python3 -c 'import dbusmock' 2>/dev/null || ! command -v zbarimg pipewire wireplumber pactl >/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock, PipeWire or zbarimg in this image"
    exit 0
fi
source "$(dirname "$0")/shell-quick.bash"

[[ ! -e /usr/sbin/ip ]] || cp -a /usr/sbin/ip "$XDG_RUNTIME_DIR/ip.real"
install -m 755 "$root/tools/dev/smoke/boost-ip.py" /usr/sbin/ip
rm -rf /tmp/boost-ip.json /run/nexus-system
mkdir -p /run/nexus-system
trap 'kill $(jobs -p) 2>/dev/null || true; [[ ! -e "$XDG_RUNTIME_DIR/ip.real" ]] || cp -a "$XDG_RUNTIME_DIR/ip.real" /usr/sbin/ip' EXIT

boost() { python3 -B "$root/tools/dev/smoke/boost-mocks.py" "$@"; }
fake polkitd
sleep 1
boost polkit yes
boost lines
helper_pid=""
helper() {
    "$bin/nexus-system-helper" >>"$out/helper.log" 2>&1 &
    helper_pid=$!
    sleep 1
}
helper
ask() { # true|false
    dbus-send --system --print-reply --reply-timeout=20000 --dest=org.nexusos.System1 \
        /org/nexusos/System1 org.nexusos.System1.SetBoost "boolean:$1" 2>&1 || true
}
# Everything of ours, one line each.
ours() {
    python3 -c 'import json
s = json.load(open("/tmp/boost-ip.json"))
for p, r in s["rules"]:
    if 30000 <= p <= 30003: print(p, r)
for t, r in s["tables"].items(): print("table", t, r)' 2>/dev/null || true
}
spread() { ours | grep -c 'iif lo lookup 21000' || true; }
pins() { ours | grep -c '^30002' || true; }
nothing() { [[ -z $(ours) && ! -e /run/nexus-system/boost ]] || fail "$1: left behind: $(ours)"; }
until_is() { # what command...
    local want=$1
    shift
    for _ in $(seq 100); do [[ $("$@") == "$want" ]] && return 0; sleep 0.1; done
    fail "$* did not become $want: $(ours)"
}

# Refusals.
nothing "before anything"
boost polkit no
[[ $(ask true) == *AccessDenied* ]] || fail "polkit's no was not heard"
nothing "refused by polkit"
boost polkit yes
boost set wifi Metered 1
[[ $(ask true) == *"two connections"* ]] || fail "a metered line was used"
boost set wifi Metered 2
boost set wifi Ip4Connectivity 2
[[ $(ask true) == *"two connections"* ]] || fail "a sign-in page was used"
boost set wifi Ip4Connectivity 4
nothing "after refusals"
pass "refused: polkit, a metered line, a sign-in page"

start_comp
start_shell
move 640 400
sleep 3
msg action quick-settings >/dev/null
sleep 1.5
shot dark-main
# The tile's arrow, then its switch.
TILE=(1240 145) BACK=(934 82) SWITCH=(1232 82)
click "${TILE[@]}"
sleep 1
shot dark-off
click "${SWITCH[@]}"
until_is 1 spread
sleep 1
shot dark-on
ours >"$out/rules-on.txt"
[[ $(pins) == 2 && -e /run/nexus-system/boost ]] || fail "not on: $(ours)"
grep -q 'table 21000 default nexthop .*dev eth0 .*nexthop .*dev lo' "$out/rules-on.txt" || fail "not both lines"
pass "on: new connections are shared, each address keeps its line"

# One line loses the internet: nothing new goes there, what runs keeps its way.
boost set wifi Ip4Connectivity 1
until_is 0 spread
[[ $(pins) == 2 && ! -e /run/nexus-system/boost ]] || fail "after the drop: $(ours)"
sleep 1
shot dark-dropped
pass "a line without internet: sharing stops, both keep their connections"
boost set wifi Ip4Connectivity 4
sleep 4
[[ $(spread) == 0 ]] || fail "it switched itself on again"

# The cable goes: its rules go with it.
ask true >/dev/null
until_is 1 spread
boost set ethernet State 30
until_is 1 pins
[[ $(spread) == 0 ]] || fail "still shared"
pass "a line that goes away takes its rules along"
boost set ethernet State 100

# Switched off by hand.
ask true >/dev/null
until_is 1 spread
ask false >/dev/null
until_is 0 spread
[[ $(pins) == 2 ]] || fail "a running download lost its line"
pass "off: nothing new is shared"

# A sign that somebody else steers, and sleep: everything goes at once.
ask true >/dev/null
/usr/sbin/ip -4 rule add priority 5270 from all lookup 52
until_is "" ours
nothing "beside a VPN"
[[ $(ask true) == *VPN* ]] || fail "switched on beside a VPN"
/usr/sbin/ip -4 rule del priority 5270
pass "another program's routing rule: all of ours goes, and it stays off"
ask true >/dev/null
until_is 1 spread
boost sleep
until_is "" ours
nothing "after sleep"
pass "sleep: all of ours goes"

# The helper dies; systemd then runs `clean` (ExecStopPost).
ask true >/dev/null
until_is 1 spread
kill -9 "$helper_pid"
"$bin/nexus-system-helper" clean >>"$out/helper.log" 2>&1 || true
nothing "after a killed helper"
helper
ask true >/dev/null
until_is 1 spread
kill -9 "$helper_pid"
helper
nothing "a new helper after a dead one"
pass "a killed helper leaves nothing, by clean and by the next start"
[[ $(/usr/sbin/ip -4 rule show | wc -l) == 3 ]] || fail "the kernel's own rules changed"

# The same in light: the panel starts out dark.
ask true >/dev/null
until_is 1 spread
msg action quick-settings >/dev/null 2>&1 || true
sleep 1
DARK=(970 259)
msg action quick-settings >/dev/null
sleep 1.5
shot dark-main-on
click "${DARK[@]}"
sleep 1.5
shot light-main-on
click "${TILE[@]}"
sleep 1
shot light-on
click "${SWITCH[@]}"
until_is 0 spread
sleep 1
shot light-off
pass "pictures taken"
