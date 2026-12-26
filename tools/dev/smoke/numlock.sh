#!/usr/bin/env bash
# Num Lock is on at start, stays as the person left it, and can be switched off
# for the next start.
source "$(dirname "$0")/lib.sh"
mkdir -p "$XDG_CONFIG_HOME/nexus"
settings="$XDG_CONFIG_HOME/nexus/settings.toml"

# Everything the compositor says about the lock keys from here on.
listen() {
    python3 -I - "$NEXUS_SOCKET" >"$out/$1.events" <<'PY' &
import socket, sys
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
s.sendall(b'{"cmd":"subscribe"}\n')
for line in s.makefile():
    if '"lock"' in line:
        print(line, end="", flush=True)
PY
    sleep 0.3
}

start_comp "" NEXUS_XWAYLAND=0
listen start
expect "Num Lock at start" true stat_of num
reload() { msg reload-config >/dev/null; sleep 0.5; }
reload
expect "after the settings are read again" true stat_of num
[[ ! -s $out/start.events ]] || fail "a notice without a key: $(cat "$out/start.events")"
pass "on at start and after a reload, with no notice"

xdotool key Num_Lock
expect "the key switches it off" false stat_of num
reload
expect "and it stays off" false stat_of num
xdotool key Num_Lock
expect "the key switches it on" true stat_of num
(($(grep -c '"num"' "$out/start.events") == 2)) || fail "two presses, two notices: $(cat "$out/start.events")"
pass "the key switches it, and a reload keeps what was chosen"
stop_comp

printf '[keyboard]\nnum_lock = false\n' >"$settings"
start_comp off NEXUS_XWAYLAND=0
sleep 0.5
expect "switched off in the settings" false stat_of num
stop_comp
pass "off at start when the settings say so"
