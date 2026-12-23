#!/usr/bin/env bash
# A real browser, headful, on a local page: its own frame gets our corners,
# shadow, snapping and menus.
source "$(dirname "$0")/lib.sh"

cat >"$out/page.html" <<'HTML'
<!doctype html><title>NexusOS test page</title>
<body style="background:#f4c430;font:48px sans-serif;margin:40px">Hello from a local page</body>
HTML
mkdir -p "$HOME/ff"
cat >"$HOME/ff/user.js" <<'JS'
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("browser.tabs.inTitlebar", 1);
JS
start_comp "" NEXUS_XWAYLAND=0
env WAYLAND_DISPLAY="$sock" MOZ_ENABLE_WAYLAND=1 firefox-esr --no-remote --profile "$HOME/ff" \
    "file://$out/page.html" >"$out/firefox.log" 2>&1 &
ff=$!
for _ in $(seq 600); do [[ $(stat_of windows) != 0 ]] && break; sleep 0.1; done
sleep 5
kill -0 $ff || fail "firefox exited"
shot firefox
expect "client-side decorations" false field 1 decorated
key super+Left
expect "snap" snapped-left field 1 state
sleep 1.5
shot snapped
[[ $(pixel snapped 320 500) == F4C430* ]] || fail "page not drawn when snapped: $(pixel snapped 320 500)"
key super+Up
key super+Up
expect "maximize" maximized field 1 state
sleep 1.5
shot maximized

# Its own menus: they open, and a click elsewhere closes them.
move 500 500
xdotool click 3
sleep 1.5
shot menu
(($(differ maximized menu) > 5000)) || fail "no context menu"
click 1100 700
sleep 1
shot menu-closed
(($(differ maximized menu-closed) < 3000)) || fail "menu did not close on an outside click"
pass "popup menus open and close on an outside click"
key alt+F4
for _ in $(seq 100); do [[ $(stat_of windows) == 0 ]] && break; sleep 0.1; done
alive "firefox closed"
pass "Firefox ESR runs, snaps, maximizes and closes ($(field 1 title 2>/dev/null || echo closed))"
stop_comp
