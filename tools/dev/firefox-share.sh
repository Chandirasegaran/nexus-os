#!/usr/bin/env bash
# Firefox shares the screen, then one window, through our portal. The clicks in
# Firefox are sent by xdotool at fixed places; screenshots of each step land in
# .scratch/smoke/firefox-share/.
source "$(dirname "$0")/smoke/lib.sh"

data="$root/crates/nexus-portal/data"
mkdir -p "$XDG_RUNTIME_DIR/portals" "$XDG_RUNTIME_DIR/profile"
cp "$data/nexus.portal" "$data/nexusos-portals.conf" "$XDG_RUNTIME_DIR/portals/"
export XDG_CURRENT_DESKTOP=NexusOS XDG_DESKTOP_PORTAL_DIR="$XDG_RUNTIME_DIR/portals"
cat >"$XDG_RUNTIME_DIR/profile/user.js" <<'PREFS'
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("trailhead.firstrun.didSeeAboutWelcome", true);
user_pref("media.navigator.permission.disabled", true);
user_pref("app.update.disabledForTesting", true);
PREFS
pipewire >"$out/pipewire.log" 2>&1 &
sleep 0.5
wireplumber >"$out/wireplumber.log" 2>&1 &
sleep 0.5

start_comp "" NEXUS_TEST_CAPTURE=0
env WAYLAND_DISPLAY="$sock" "$bin/nexus-portal" >"$out/portal.log" 2>&1 &
env WAYLAND_DISPLAY="$sock" /usr/libexec/xdg-desktop-portal >"$out/xdp.log" 2>&1 &
sleep 1.5
env -u DISPLAY XDG_SESSION_TYPE=wayland WAYLAND_DISPLAY="$sock" MOZ_ENABLE_WAYLAND=1 firefox-esr --no-remote \
    --profile "$XDG_RUNTIME_DIR/profile" "file://$root/tools/dev/share.html" >"$out/firefox.log" 2>&1 &
sleep 12
title() { msg windows | python3 -c 'import json,sys; print(" | ".join(w["title"] for w in json.load(sys.stdin)["windows"]))'; }
shot 1-page
# asked: click the page's button and wait for our chooser.
asked() {
    click 640 300
    for _ in $(seq 40); do
        [[ $(title) == *"Share your screen"* ]] && break
        sleep 0.25
    done
    [[ $(title) == *"Share your screen"* ]] || fail "no chooser: $(title)"
    sleep 1
}
got() {
    for _ in $(seq 40); do
        [[ $(title) == *"got "*" frames "* ]] && return
        sleep 0.25
    done
    shot failed
    msg windows
    fail "Firefox got no pictures: $(title)"
}
asked
shot 2-asked
key Return
got
sleep 1
shot 3-screen
[[ $(title) == *"got 1280x800 "* ]] || fail "whole screen: $(title)"
pass "Firefox shares the whole screen: $(title)"

open_foot 1 -W 40x10
click 1000 60
sleep 0.5
key F5
sleep 3
asked
key Tab Tab Return
sleep 1
shot 4-windows
key Tab Tab Return
got
sleep 1
shot 5-window
[[ $(title) != *"got 1280x800 "* ]] || fail "window: $(title)"
pass "Firefox shares one window: $(title)"
stop_comp
