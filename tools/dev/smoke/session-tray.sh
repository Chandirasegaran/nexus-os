#!/usr/bin/env bash
# The whole session: the tray is there before the person's own programs.
source "$(dirname "$0")/lib.sh"
python3 -c 'import dbus, gi' 2>/dev/null || { echo "SKIP [$name]: no python3-dbus in this image"; exit 0; }
said="$out/tray.log"
: >"$said"
mkdir -p "$XDG_CONFIG_HOME/autostart"
printf '[Desktop Entry]\nType=Application\nName=Red\nExec=python3 -B %s pixels red E02020 %s\n' \
    "$root/tools/dev/smoke/tray-app.py" "$said" >"$XDG_CONFIG_HOME/autostart/red.desktop"
# The session gives the window manager no display; this one needs the test's.
printf '#!/bin/sh\nDISPLAY=%s exec "%s"\n' "$DISPLAY" "$bin/nexus-comp" >"$out/comp-here"
chmod +x "$out/comp-here"
session() { # log, extra environment
    env NEXUS_JOURNAL=0 NEXUS_COMP="$out/comp-here" NEXUS_SHELL="$bin/nexus-shell" "${@:2}" \
        "$bin/nexus-session" >"$out/$1.log" 2>&1 &
    session_pid=$!
}
over() {
    kill -TERM "$session_pid"
    for _ in $(seq 80); do kill -0 "$session_pid" 2>/dev/null || return 0; sleep 0.1; done
    fail "the session did not end"
}
# Only this session's: other tests run beside this one.
ours() { pgrep -P "$session_pid" "$@" || true; }
session with NEXUS_TRAY_WATCHER="$bin/nexus-tray-watcher"
wait_for "$said" '^red: tray true$' || fail "no tray for a program started at sign-in"
! grep -q 'no tray' "$said" || fail "the program came before the tray"
pass "a program started at sign-in finds the tray"
for p in $(ours -f "nexus-(shell|tray-watcher)|tray-app.py"); do
    grep -q '^SigBlk:.*0000$' "/proc/$p/status" || fail "$(tr '\0' ' ' <"/proc/$p/cmdline") does not hear signals"
done
pass "what the session starts can be asked to stop"
kill "$(ours -f nexus-tray-watcher)"
wait_for "$said" '^red: tray true$' 2 || fail "the tray list did not come back"
pass "a stopped tray list comes back"
all=$(ours)
over
sleep 0.5
for p in $all; do ! kill -0 "$p" 2>/dev/null; done || fail "something stayed after signing out"
pass "signing out takes all of it along"
: >"$said"
session without NEXUS_TRAY_WATCHER=/nowhere
wait_for "$said" '^red: no tray' || fail "without a tray list the programs do not start"
over
pass "without a tray list the person's programs start all the same"
