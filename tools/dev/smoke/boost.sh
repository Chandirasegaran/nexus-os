#!/usr/bin/env bash
# Network boost: the tile, its page and the real root helper, against a fake
# NetworkManager, polkit and `ip`. What the kernel then does with the rules is
# not tested here (tools/dev/boost-netns.sh does that, with the needed rights).
# It shares /run/nexus-system with get.sh, so the two run one after another:
# accounts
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

[[ ! -e /usr/sbin/ip ]] || cp -a /usr/sbin/ip /usr/sbin/ip.real
install -m 755 "$root/tools/dev/smoke/boost-ip.py" /usr/sbin/ip
rm -rf /tmp/boost-ip.json /run/nexus-system
mkdir -p /run/nexus-system
# The mark that it is on would show the tile in the tests after this one.
trap 'kill $(jobs -p) 2>/dev/null || true; [[ ! -e /usr/sbin/ip.real ]] || mv -f /usr/sbin/ip.real /usr/sbin/ip; rm -rf /tmp/boost-ip.json /run/nexus-system' EXIT

boost() { python3 -B "$root/tools/dev/smoke/boost-mocks.py" "$@"; }
fake polkitd
sleep 1
boost polkit yes
boost lines
boost phone
helper_pid=""
helper() {
    "$bin/nexus-system-helper" >>"$out/helper.log" 2>&1 &
    helper_pid=$!
    sleep 1
}
helper
ask() { # true|false [UUIDs to leave out, with commas]
    dbus-send --system --print-reply --reply-timeout=20000 --dest=org.nexusos.System1 \
        /org/nexusos/System1 org.nexusos.System1.SetBoost "boolean:$1" "array:string:${2:-}" 2>&1 || true
}
# The method of a desktop that knows about metered connections.
ask_allowing() { # UUIDs of the metered ones allowed, with commas
    dbus-send --system --print-reply --reply-timeout=20000 --dest=org.nexusos.System1 \
        /org/nexusos/System1 org.nexusos.System1.SetBoostAllowing boolean:true array:string: \
        "array:string:${1:-}" 2>&1 || true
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
pins() { ours | grep -c '^30001' || true; }
nothing() { [[ -z $(ours) && ! -e /run/nexus-system/boost ]] || fail "$1: left behind: $(ours)"; }
until_is() { # what command...
    local want=$1
    shift
    for _ in $(seq 100); do [[ $("$@") == "$want" ]] && return 0; sleep 0.1; done
    fail "$* did not become $want: $(ours)"
}

ETH=aaaaaaaa-0000-0000-0000-000000000001
WIFI=bbbbbbbb-0000-0000-0000-000000000002
PHONE=cccccccc-0000-0000-0000-000000000003
# Whether the line with this gateway number takes new connections.
takes() { ours | grep '^table 21000' | grep -c "192.168.$1.1 " || true; }
used() { wc -w </run/nexus-system/boost 2>/dev/null || echo 0; }
# 1 if the settings name the connection in this list of [boost].
listed() { # off|metered UUID
    python3 -c 'import sys, tomllib
try:
    with open(sys.argv[3], "rb") as f:
        print(int(sys.argv[2] in tomllib.load(f).get("boost", {}).get(sys.argv[1], [])))
except FileNotFoundError:
    print(0)' "$1" "$2" "$XDG_CONFIG_HOME/nexus/settings.toml"
}

# Refusals.
nothing "before anything"
boost polkit no
[[ $(ask true) == *AccessDenied* ]] || fail "polkit's no was not heard"
nothing "refused by polkit"
boost polkit yes
for bad in eth0 "$ETH,x" "$(printf "$ETH,%.0s" $(seq 33))"; do
    [[ $(ask true "${bad%,}") == *InvalidArgs* ]] || fail "took a bad choice: ${bad:0:60}"
done
nothing "refused: a bad choice"
boost set wifi Ip4Connectivity 2
boost set phone Ip4Connectivity 3
[[ $(ask true) == *"two connections"* ]] || fail "a sign-in page was used"
boost set wifi Ip4Connectivity 4
boost set phone Ip4Connectivity 4
[[ $(ask_allowing eth0) == *InvalidArgs* ]] || fail "took a bad list of metered connections"
boost polkit no
[[ $(ask_allowing "$PHONE") == *AccessDenied* ]] || fail "polkit's no was not heard by the new method"
boost polkit yes
nothing "after refusals"
pass "refused: polkit, a bad choice, only one line with internet"

# The phone is metered: the old method never uses it, the new one only if named.
ask true >/dev/null
until_is 2 used
[[ $(takes 3) == 0 ]] || fail "a metered line was used unasked: $(ours)"
ask_allowing "$PHONE" >/dev/null
until_is 3 used
[[ $(takes 3) == 1 ]] || fail "an allowed metered line was not used: $(ours)"
# A line that becomes metered while Boost is on leaves; the allowed one stays.
boost set wifi Metered 1
until_is 2 used
[[ $(takes 2) == 0 && $(takes 3) == 1 ]] || fail "became metered and stayed: $(ours)"
boost set wifi Metered 2
until_is 3 used
ask true >/dev/null
until_is 2 used
[[ $(takes 3) == 0 ]] || fail "the old method kept a metered line: $(ours)"
boost sleep
until_is "" ours
nothing "after sleep"
pass "a metered line is used only when allowed, also one that becomes metered"

# Places on the Boost page: the tile's arrow, the switch, then each row.
TILE=(1240 145) BACK=(934 82) SWITCH=(1232 82)
ROW_ETH=(1232 228) ROW_WIFI=(1232 266) ROW_PHONE=(1232 307) DARK=(970 259)

start_comp
start_shell
move 640 400
sleep 3
msg action quick-settings >/dev/null
sleep 1.5
shot dark-tile-off
click "${TILE[@]}"
sleep 1
shot dark-off
# Choosing before Boost is on: kept, and nothing is loaded. The metered phone's
# switch starts off.
click "${ROW_PHONE[@]}"
until_is 1 listed metered "$PHONE"
click "${ROW_PHONE[@]}"
until_is 1 listed off "$PHONE"
[[ $(listed metered "$PHONE") == 0 ]] || fail "still allowed"
sleep 0.5
nothing "choosing while off"
click "${SWITCH[@]}"
until_is 2 used
[[ $(takes 3) == 0 && $(takes 1) == 1 && $(takes 2) == 1 ]] || fail "the choice was not heard: $(ours)"
pass "chosen while off: the phone is left out when Boost goes on"

# A change works at once.
click "${ROW_PHONE[@]}"
until_is 3 used
[[ $(takes 3) == 1 && $(listed off "$PHONE") == 0 && $(listed metered "$PHONE") == 1 ]] ||
    fail "not all three: $(ours)"
move 640 400
sleep 1
shot dark-all
click "${ROW_WIFI[@]}"
until_is 2 used
sleep 1
[[ $(takes 2) == 0 && $(pins) == 2 ]] || fail "Wi-Fi still takes new ones, or lost what runs: $(ours)"
move 640 400
shot dark-one-off
click "${BACK[@]}"
sleep 1
shot dark-tile-two
click "${TILE[@]}"
sleep 1
pass "a switch takes a line out at once, and what runs on it keeps its way"

# Only one chosen: on, but nothing shared; a second one starts it again.
click "${ROW_PHONE[@]}"
until_is 0 spread
sleep 1
[[ -e /run/nexus-system/boost && $(used) == 0 ]] || fail "switched off instead of waiting"
move 640 400
shot dark-one-left
click "${BACK[@]}"
sleep 1
shot dark-tile-none
click "${TILE[@]}"
sleep 1
click "${ROW_PHONE[@]}"
until_is 1 spread
pass "one left: nothing is shared, a second one starts it again"

# The same choice after unplugging, sleep and a new desktop.
boost set wifi State 30
sleep 4
boost set wifi State 100
sleep 4
[[ $(takes 2) == 0 && $(listed off "$WIFI") == 1 ]] || fail "a connection that came back was used: $(ours)"
boost sleep
until_is "" ours
nothing "after sleep"
[[ $(listed off "$WIFI") == 1 ]] || fail "sleep lost the choice"
sleep 1
click "${SWITCH[@]}"
until_is 2 used
[[ $(takes 2) == 0 ]] || fail "after sleep the choice was not sent"
pass "the choice holds through unplugging and sleep"

# A line without internet leaves by itself and says why.
click "${ROW_WIFI[@]}"
until_is 3 used
boost set wifi Ip4Connectivity 2
until_is 2 used
sleep 1
move 640 400
shot dark-sign-in
boost set wifi Ip4Connectivity 4
until_is 3 used

# Only one connection with internet: Boost goes off, what runs stays.
boost set wifi Ip4Connectivity 1
boost set phone State 30
until_is 0 spread
[[ ! -e /run/nexus-system/boost ]] || fail "still on with one line: $(ours)"
sleep 1
shot dark-only-one
boost set wifi Ip4Connectivity 4
boost set phone State 100
sleep 4
[[ $(spread) == 0 ]] || fail "it switched itself on again"
pass "one connection with internet: Boost goes off and stays off"

# The cable goes: its rules go with it.
ask true >/dev/null
until_is 1 spread
boost set ethernet State 30
until_is 1 pins
pass "a line that goes away takes its rules along"
boost set ethernet State 100

ask true >/dev/null
/usr/sbin/ip -4 rule add priority 5270 from all lookup 52
until_is "" ours
nothing "beside a VPN"
[[ $(ask true) == *VPN* ]] || fail "switched on beside a VPN"
/usr/sbin/ip -4 rule del priority 5270
pass "another program's routing rule: all of ours goes, and it stays off"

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

# The same pictures in light: the panel starts out dark.
msg action quick-settings >/dev/null 2>&1 || true
sleep 1
msg action quick-settings >/dev/null
sleep 1.5
click "${BACK[@]}"
sleep 1
click "${DARK[@]}"
sleep 1.5
shot light-tile-off
click "${TILE[@]}"
sleep 1
shot light-off
click "${SWITCH[@]}"
until_is 3 used
sleep 1
move 640 400
shot light-all
click "${BACK[@]}"
sleep 1
shot light-tile-all
click "${TILE[@]}"
sleep 1
click "${ROW_WIFI[@]}"
until_is 2 used
sleep 1
move 640 400
shot light-one-off
click "${ROW_PHONE[@]}"
until_is 0 spread
sleep 1
move 640 400
shot light-one-left
pass "pictures taken"
