#!/usr/bin/env bash
# Touch screen (tap, edge tap, edge swipe, three-finger swipe, lock screen
# guard, settings) and rotated screen (swapped size, pointer hit, grim).
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"

printf '[appearance]\ndark = true\n' >"$conf"
printf '#!/bin/sh\necho $$ >%q\nexec swaylock -c 112233\n' "$out/lock.pid" >"$out/locker.sh"
chmod +x "$out/locker.sh"

active() { msg outputs | python3 -c 'import json,sys; o=json.load(sys.stdin)["outputs"][0]; print(o["active_workspace"], o["workspaces"])'; }
out_geom() { msg outputs | python3 -c 'import json,sys; o=json.load(sys.stdin)["outputs"][0]; print(o["rect"]["w"], o["rect"]["h"], o["transform"])'; }

send_touch() {
    python3 - "$@" <<'PY'
import json, os, socket, sys, time
s = socket.socket(socket.AF_UNIX)
s.connect(os.environ["NEXUS_SOCKET"])
f = s.makefile("r")
for item in sys.argv[1:]:
    if item.startswith("sleep:"):
        time.sleep(float(item.split(":", 1)[1]))
        continue
    s.sendall((item + "\n").encode())
    reply = json.loads(f.readline())
    if reply.get("reply") != "ok":
        raise SystemExit(f"test input failed: {reply}")
PY
}

tap_touch() {
    send_touch \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-down\",\"finger\":0,\"x\":$1,\"y\":$2}}" \
        "sleep:0.05" \
        '{"cmd":"test","input":{"type":"touch-up","finger":0}}'
    sleep 0.2
}

swipe_three() {
    local dx="$1"
    local step=$((dx / 4))
    send_touch \
        '{"cmd":"test","input":{"type":"touch-down","finger":0,"x":400,"y":400}}' \
        '{"cmd":"test","input":{"type":"touch-down","finger":1,"x":450,"y":400}}' \
        '{"cmd":"test","input":{"type":"touch-down","finger":2,"x":500,"y":400}}' \
        "sleep:0.05" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":0,\"x\":$((400 + step)),\"y\":400}}" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":1,\"x\":$((450 + step)),\"y\":400}}" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":2,\"x\":$((500 + step)),\"y\":400}}" \
        "sleep:0.05" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":0,\"x\":$((400 + 2 * step)),\"y\":400}}" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":1,\"x\":$((450 + 2 * step)),\"y\":400}}" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":2,\"x\":$((500 + 2 * step)),\"y\":400}}" \
        "sleep:0.05" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":0,\"x\":$((400 + 4 * step)),\"y\":400}}" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":1,\"x\":$((450 + 4 * step)),\"y\":400}}" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":2,\"x\":$((500 + 4 * step)),\"y\":400}}" \
        "sleep:0.05" \
        '{"cmd":"test","input":{"type":"touch-up","finger":2}}' \
        '{"cmd":"test","input":{"type":"touch-up","finger":1}}' \
        '{"cmd":"test","input":{"type":"touch-up","finger":0}}'
    sleep 0.5
}

edge_swipe() {
    local x0="$1" y0="$2" x1="$3" y1="$4"
    send_touch \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-down\",\"finger\":0,\"x\":$x0,\"y\":$y0}}" \
        "sleep:0.04" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":0,\"x\":$(( (x0 + x1) / 2 )),\"y\":$(( (y0 + y1) / 2 ))}}" \
        "sleep:0.04" \
        "{\"cmd\":\"test\",\"input\":{\"type\":\"touch-motion\",\"finger\":0,\"x\":$x1,\"y\":$y1}}" \
        "sleep:0.04" \
        '{"cmd":"test","input":{"type":"touch-up","finger":0}}'
    sleep 0.4
}

start_comp "" NEXUS_LOCKER="$out/locker.sh" NEXUS_XWAYLAND=0
expect "touch capability reported" true stat_of touch
start_shell

# 1. Tap and edge tap reach a program (`probe`).
client "$bin/examples/probe" window >"$out/probe.log" 2>&1 &
probe_pid=$!
wait_for "$out/probe.log" '^ready'
msg '{"cmd":"maximize","id":1,"on":true}' >/dev/null
expect "probe maximized" maximized field 1 state
read -r px py pw ph <<<"$(rect 1)"

tap_touch $((px + pw / 2)) $((py + ph / 2))
wait_for "$out/probe.log" '^touch down 0 ' 1
wait_for "$out/probe.log" '^touch up 0' 1

tap_touch 1276 $((py + ph / 2))
wait_for "$out/probe.log" '^touch down 0 ' 2
wait_for "$out/probe.log" '^touch up 0' 2
pass "tap and edge tap reach the program"

# 2. Three fingers cancel the program's touch and change the workspace.
key super+ctrl+d
expect "second workspace created" "1 2" active
key super+ctrl+Left
expect "back on workspace 0" "0 2" active

swipe_three -240
wait_for "$out/probe.log" '^touch cancel' 1
expect "three fingers switch workspace" "1 2" active
swipe_three 240
expect "three fingers switch back" "0 2" active
pass "three fingers cancel client touch and switch workspaces"

# 3. Right edge swipe opens quick settings.
shot before-qs
edge_swipe 1276 400 1160 400
wait_for "$log" 'edge swipe: quick settings' 1
sleep 0.4
shot after-qs
(($(differ_in 380x450+880+45 before-qs after-qs) > 5000)) || fail "quick settings did not open"
key Escape
sleep 0.4
pass "edge swipe opens quick settings"

# 4. Nothing reacts while locked.
msg action lock >/dev/null
expect "locked" true stat_of locked
sleep 1.2
edge_swipe 4 400 120 400
swipe_three -240
edge_swipe 1276 400 1160 400
expect "still locked" true stat_of locked
expect "overview stayed closed" false stat_of overview
expect "workspace stayed at 0" "0 2" active
! grep -q 'edge swipe: overview' "$log" || fail "edge swipe reacted while locked"
kill -USR1 "$(cat "$out/lock.pid")"
expect "unlocked" false stat_of locked
sleep 0.6
pass "nothing reacts while locked"

kill "$probe_pid" 2>/dev/null || true
wait "$probe_pid" 2>/dev/null || true
expect "probe closed" 0 nwin

# 5. Settings shows touchscreen edge swipes and Three fingers.
start --page mouse
is "mouse page" mouse 'a["page"]'
is "edge swipes row shown" true '"touch-edge-swipes" in r'
is "three fingers shown" true '"gesture-workspaces" in r'
sleep 0.4
shot touch-settings
at touch-edge-swipes
kept "edge swipes off" false touch edge_swipes
at touch-edge-swipes
kept "edge swipes back on" true touch edge_swipes
quit
pass "settings shows touchscreen options"

# 6. Monitor turned by 90: swapped size, click lands on the right button, grim matches.
msg '{"cmd":"configure-outputs","outputs":[{"name":"winit","enabled":true,"x":0,"y":0,"scale":1.0,"transform":"90"}]}' >/dev/null
expect "monitor turned 90" "800 1280 90" out_geom
sleep 0.4

export NEXUS_CALCULATOR_DEBUG="$XDG_RUNTIME_DIR/calc.sock"
env WAYLAND_DISPLAY="$sock" "$bin/nexus-calc" >>"$out/calc.log" 2>&1 &
calc_pid=$!
for _ in $(seq 60); do
    python3 -c 'import socket,os; s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_CALCULATOR_DEBUG"])' 2>/dev/null \
        && [[ $(nwin) -ge 1 ]] && break
    sleep 0.1
done
sleep 0.5
read -r cx cy _ _ <<<"$(rect "$(msg windows | python3 -c 'import json,sys; print(json.load(sys.stdin)["windows"][-1]["id"])')")"
# Desktop (cx + 65, cy + 363) is button "7" in nexus-calc; under 90° in 1280x800 winit: wx = dy, wy = 800 - dx.
click $((cy + 363)) $((800 - (cx + 65)))
sleep 0.4
calc_entry=$(python3 -c 'import json,os,socket
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_CALCULATOR_DEBUG"]); s.sendall(b"state\n")
w=json.loads(s.makefile().read())["windows"][-1]; print(w["app"]["entry"])')
[[ "$calc_entry" == "7" ]] || fail "click on turned screen hit '$calc_entry', wanted '7'"
shot touch-turned

WAYLAND_DISPLAY="$sock" timeout 10 grim "$out/grim-turned.png" || fail "grim failed"
[[ $(identify -format '%wx%h' "$out/grim-turned.png") == 800x1280 ]] || \
    fail "grim size $(identify -format '%wx%h' "$out/grim-turned.png"), wanted 800x1280"
pass "turned 90: swapped size 800x1280, click hit button 7, grim captured 800x1280"

kill "$calc_pid" 2>/dev/null || true
kill "$shell_pid" 2>/dev/null || true
stop_comp
