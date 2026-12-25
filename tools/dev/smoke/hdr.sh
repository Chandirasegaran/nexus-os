#!/usr/bin/env bash
# HDR on the nested screen, which no monitor is needed for: what goes to the
# "monitor" is the PQ signal, what screenshots get is sRGB again.
source "$(dirname "$0")/lib.sh"

# near SHOT X Y R G B WITHIN: one pixel of a picture.
near() {
    local got
    got=$(convert "$out/$1.png" -format "%[fx:int(255*p{$2,$3}.r+.5)] %[fx:int(255*p{$2,$3}.g+.5)] %[fx:int(255*p{$2,$3}.b+.5)]" info:)
    python3 -c '
import sys
got, want, within = list(map(int, sys.argv[1].split())), list(map(int, sys.argv[2:5])), int(sys.argv[5])
sys.exit(any(abs(g - w) > within for g, w in zip(got, want)))' "$got" "$4" "$5" "$6" "$7" ||
        fail "$1 at $2,$3 is $got, not $4 $5 $6"
}
# pq R G B [NITS]: the signal of an SDR colour on a screen with that SDR white.
pq() {
    python3 - "$@" <<'PY'
import sys
r, g, b = (int(v) / 255 for v in sys.argv[1:4])
nits = float(sys.argv[4]) if len(sys.argv) > 4 else 203
lin = [v ** 2.2 for v in (r, g, b)]
m = ((0.627404, 0.329283, 0.043313), (0.069097, 0.919540, 0.011362), (0.016391, 0.088013, 0.895595))
def enc(l):
    p = (l * nits / 10000) ** (2610 / 16384)
    return ((3424 / 4096 + 2413 / 128 * p) / (1 + 2392 / 128 * p)) ** (2523 / 4096 * 128)
print(*(round(255 * enc(sum(a * c for a, c in zip(row, lin)))) for row in m))
PY
}
grab() { WAYLAND_DISPLAY=$sock timeout 10 grim "$out/$1.png" || fail "grim"; }
paint() { # id colour
    open_foot "$1" -o colors.background="$2" --maximized
    move 1100 600
    sleep 0.5
}

# Without HDR, for comparison.
start_comp sdr NEXUS_XWAYLAND=0
shot plain-empty
paint 1 3366cc
shot plain-blue
grab plain-blue-shot
near plain-blue 640 400 51 102 204 2
stop_comp

start_comp hdr NEXUS_XWAYLAND=0 NEXUS_TEST_HDR=1
shot hdr-empty
read -r r g b <<<"$(convert "$out/plain-empty.png" -format "%[fx:int(255*p{100,600}.r+.5)] %[fx:int(255*p{100,600}.g+.5)] %[fx:int(255*p{100,600}.b+.5)]" info:)"
read -r wr wg wb <<<"$(pq "$r" "$g" "$b")"
near hdr-empty 100 600 "$wr" "$wg" "$wb" 2
paint 1 3366cc
shot hdr-blue
read -r wr wg wb <<<"$(pq 51 102 204)"
near hdr-blue 640 400 "$wr" "$wg" "$wb" 2
pass "colours reach the monitor as PQ at 203 nits"
grab hdr-blue-shot
near hdr-blue-shot 640 400 51 102 204 2
# The whole picture: only soft edges may differ, as light is mixed now.
n=$(compare -metric AE -fuzz 2% "$out/plain-blue-shot.png" "$out/hdr-blue-shot.png" null: 2>&1) || true
awk -v n="$n" 'BEGIN { exit !(n < 1280 * 800 / 50) }' || fail "the screenshot differs in $n pixels"
pass "screenshots of an HDR screen look as without HDR ($n pixels differ)"

before=$(stat_of frames)
sleep 2
expect "nothing drawn while idle" "$before" stat_of frames

msg '{"cmd":"night-light","kelvin":3000}' >/dev/null
sleep 0.5
shot hdr-night
convert "$out/hdr-night.png" -format '%[fx:int(255*p{640,400}.b)]' info: >"$out/night.txt"
read -r _ _ wb <<<"$(pq 51 102 204)"
(($(cat "$out/night.txt") < wb - 8)) || fail "no night light in HDR"
grab hdr-night-shot
near hdr-night-shot 640 400 51 102 204 2
pass "night light warms the HDR picture, not screenshots"
msg '{"cmd":"night-light","kelvin":0}' >/dev/null
stop_comp

switch() { # true|false
    msg '{"cmd":"configure-outputs","outputs":[{"name":"winit","enabled":true,"x":0,"y":0,"scale":1.0,"hdr":'"$1"'}]}' |
        grep -q '"reply":"ok"' || fail "cannot switch HDR"
    sleep 0.8
}

# Switched on and off again: the picture is the one from before, to the bit.
start_comp switch NEXUS_XWAYLAND=0 NEXUS_TEST_HDR=off
if WAYLAND_DISPLAY=$sock timeout 5 "$bin/examples/colour" 1 2 3 >"$out/none.client" 2>&1; then :; fi
grep -q 'colour management' "$out/none.client" || fail "colour management offered with HDR off"
pass "with HDR off apps are not offered colour management"
paint 1 3366cc
shot before
switch true
shot between
(($(differ before between) > 100000)) || fail "HDR did not change the signal"
switch false
shot after
[[ $(differ before after) == 0 ]] || fail "$(differ before after) pixels stayed different after HDR"
shot plain-off
[[ $(differ plain-blue plain-off) == 0 ]] || fail "a monitor with HDR off draws otherwise than one without"
pass "with HDR off the picture is the same to the bit, also after HDR was on"
stop_comp

start_comp white NEXUS_XWAYLAND=0 NEXUS_TEST_HDR=1
paint 1 ffffff
shot hdr-white
near hdr-white 640 400 148 148 148 2
pass "white is shown at the SDR brightness"
stop_comp
# A client that says what its pixels mean.
paint_as() { # name R G B kind
    env WAYLAND_DISPLAY="$sock" "$bin/examples/colour" "$2" "$3" "$4" "$5" >"$out/$1.client" 2>&1 &
    foot_pid=$!
    wait_for "$out/$1.client" '^shown'
    move 1100 600
    sleep 0.5
}
# tone R G B NITS_OF_SDR_WHITE PEAK_NITS: a PQ BT.2020 colour in a screenshot.
tone() {
    python3 - "$@" <<'PY'
import sys
r, g, b, sdr, top = (float(v) for v in sys.argv[1:6])
def dec(v):
    p = (v / 255) ** (32 / 2523)
    return (max(p - 3424 / 4096, 0) / (2413 / 128 - 2392 / 128 * p)) ** (16384 / 2610) * 10000 / sdr
lin = [dec(v) for v in (r, g, b)]
m = ((1.660491, -0.587641, -0.072850), (-0.124550, 1.132900, -0.008349), (-0.018151, -0.100579, 1.118730))
c = [max(sum(a * x for a, x in zip(row, lin)), 0) for row in m]
hi, peak = max(c), top / sdr
y = min(hi, 1)
if peak > 1:
    y = hi
    if hi > 0.75:
        d = min(hi, peak) - 0.75
        y = 0.75 + d / (1 + d * (4 - 1 / (peak - 0.75)))
k = y / hi if hi else 0
enc = lambda v: v ** (1 / 2.2)
print(*(round(255 * enc(min(v * k, 1))) for v in c))
PY
}

start_comp pq NEXUS_XWAYLAND=0 NEXUS_TEST_HDR=1
paint_as pq 160 120 90 pq
wait_for "$out/pq.client" '^preferred primaries=Bt2020 tf=St2084Pq reference=203 max=1000'
pass "a client is told the screen likes PQ and BT.2020"
shot pq-screen
near pq-screen 640 400 160 120 90 2
pass "PQ content reaches the monitor as it was sent"
grab pq-shot
read -r wr wg wb <<<"$(tone 160 120 90 203 1000)"
near pq-shot 640 400 "$wr" "$wg" "$wb" 2
pass "screenshots of PQ content are tone mapped"
kill "$foot_pid"
sleep 0.5
paint_as scrgb 255 255 255 scrgb
shot scrgb-screen
# 1.0 of scRGB is 80 nits.
near scrgb-screen 640 400 124 124 124 2
pass "extended linear content is 80 nits at 1.0"
stop_comp

# A browser playing HDR video: a page that says nothing, the video beside it.
start_comp browser NEXUS_XWAYLAND=0 NEXUS_TEST_HDR=1
paint_as browser 20 20 20 browser
shot browser-screen
read -r wr wg wb <<<"$(pq 20 20 20)"
near browser-screen 150 650 "$wr" "$wg" "$wb" 2
near browser-screen 640 350 160 120 90 2
pass "a dark page is as dark as without HDR, its HDR video goes through as sent"
grab browser-shot
near browser-shot 150 650 20 20 20 2
read -r wr wg wb <<<"$(tone 160 120 90 203 1000)"
near browser-shot 640 350 "$wr" "$wg" "$wb" 2
pass "screenshots of the page and the video"
stop_comp

# The Firefox we ship only looks for HDR when told to.
python3 -c '
import json, sys
p = json.load(open(sys.argv[1]))["policies"]["Preferences"]["gfx.color_management.hdr"]
sys.exit(p != {"Value": True, "Status": "default"})' "$(dirname "$0")/../../../distro/overlay/etc/firefox/policies/policies.json" ||
    fail "Firefox is not told to use HDR"
pass "Firefox is told to use HDR"

# A real Firefox (the container's ESR): does it offer websites HDR video?
# NAME, then the preference.
ask_firefox() {
    local profile="$HOME/ff-$1"
    mkdir -p "$profile"
    cat >"$out/dr.html" <<'HTML'
<!doctype html><title>dr</title><body><script>
document.body.style.background =
    matchMedia('(video-dynamic-range: high)').matches ? '#00ff00' : '#ff0000';
</script></body>
HTML
    printf 'user_pref("%s", %s);\n' browser.shell.checkDefaultBrowser false \
        browser.aboutwelcome.enabled false datareporting.policy.dataSubmissionEnabled false \
        toolkit.telemetry.reportingpolicy.firstRun false gfx.color_management.hdr "$2" >"$profile/user.js"
    start_comp "$1" NEXUS_XWAYLAND=0 NEXUS_TEST_HDR=1
    env WAYLAND_DISPLAY="$sock" MOZ_ENABLE_WAYLAND=1 firefox-esr --no-remote --profile "$profile" \
        "file://$out/dr.html" >"$out/$1.firefox" 2>&1 &
    local ff=$!
    for _ in $(seq 600); do [[ $(stat_of windows) != 0 ]] && break; sleep 0.1; done
    sleep 8
    grab "$1"
    kill "$ff"
    stop_comp
}
ask_firefox ff-hdr true
near ff-hdr 640 500 0 255 0 3
ask_firefox ff-plain false
near ff-plain 640 500 255 0 0 3
pass "Firefox offers HDR video with the preference, and not without it"

start_comp pq-off NEXUS_XWAYLAND=0 NEXUS_TEST_HDR=1
paint_as sdr 160 120 90 pq
switch false
sleep 0.5
grep '^preferred' "$out/sdr.client" | tail -1 | grep -q 'primaries=Srgb tf=Srgb\|tf=Srgb primaries=Srgb' || fail "preferred: $(cat "$out/sdr.client")"
shot sdr-screen
near sdr-screen 640 400 "$wr" "$wg" "$wb" 2
pass "PQ content left on a screen now in SDR is brought down"
stop_comp

! grep -q "frame failed\|render failed\|shaders unavailable" "$out"/comp*.log || fail "drawing errors"
