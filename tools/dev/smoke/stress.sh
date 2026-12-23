#!/usr/bin/env bash
# A hostile client, a kill mid-drag, and many open/close cycles.
source "$(dirname "$0")/lib.sh"

start_comp "" NEXUS_XWAYLAND=0 RUST_LOG=info,smithay=error
chaos="$bin/examples/chaos"
for seed in 1 2 3 4 5 6; do
    env WAYLAND_DISPLAY="$sock" timeout 30 "$chaos" fuzz "$seed" >"$out/fuzz$seed.log" 2>&1 || true
    alive "fuzz seed $seed"
done
# Meanwhile, keys and clicks.
env WAYLAND_DISPLAY="$sock" "$chaos" fuzz 7 >"$out/fuzz7.log" 2>&1 &
for k in super+Left super+Up super+Tab Escape alt+Tab super+d super+d super+ctrl+d super+ctrl+F4; do
    key $k
    click 640 420
done
wait $! || true
alive "fuzz with input"
pass "compositor survives a hostile client"

open_foot_any() {
    env WAYLAND_DISPLAY="$sock" foot -o cursor.blink=no >"$out/foot.log" 2>&1 &
    foot_pid=$!
    for _ in $(seq 100); do [[ $(stat_of windows) != 0 ]] && break; sleep 0.1; done
    sleep 0.5
}
open_foot_any
id=$(msg windows | python3 -c 'import json,sys; print(json.load(sys.stdin)["windows"][0]["id"])')
read -r x y w h <<<"$(rect "$id")"
move $((x + 100)) $((y + 20))
xdotool mousedown 1
move $((x + 200)) $((y + 90))
kill -KILL "$foot_pid"
sleep 0.5
move 2 400
xdotool mouseup 1
sleep 0.5
alive "client killed mid-drag"
expect "gone" 0 stat_of windows
pass "client killed mid-drag"

cycle() { env WAYLAND_DISPLAY="$sock" timeout 60 "$chaos" cycles "$1" >>"$out/cycles.log" 2>&1 || fail "cycle client"; }
# llvmpipe's arenas settle in steps, so a single before/after pair lies. A leak
# keeps growing, batch after batch: require that growth stops.
cycle 200
sleep 1
previous=$(pss "$comp_pid")
for batch in 1 2 3 4; do
    cycle 200
    sleep 1
    now=$(pss "$comp_pid")
    echo "   PSS after $((200 + batch * 200)) open/close cycles: $now MB"
    flat=$(python3 -c "print(int($now - $previous < 3))")
    previous=$now
    ((flat == 0 || batch < 2)) || break
done
((flat == 1)) || fail "memory keeps growing"
alive "open/close cycles"
expect "nothing left" 0 stat_of windows
expect "no ghosts left" 0 stat_of closing
pass "hundreds of open/close cycles, no crash and no growth beyond noise"
stop_comp
