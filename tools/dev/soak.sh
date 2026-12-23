#!/usr/bin/env bash
# Ten minutes of sharing a screen that changes 60 times a second: frames keep
# coming and neither the window manager nor the portal grows. Then sharing
# ends and nothing more is drawn. Not part of the smoke run (it is slow):
#   tools/dev/soak.sh [seconds]      after tools/dev/smoke.sh built everything
source "$(dirname "$0")/smoke/lib.sh"
seconds="${1:-600}"

data="$root/crates/nexus-portal/data"
mkdir -p "$XDG_RUNTIME_DIR/portals"
cp "$data/nexus.portal" "$data/nexusos-portals.conf" "$XDG_RUNTIME_DIR/portals/"
export XDG_CURRENT_DESKTOP=NexusOS XDG_DESKTOP_PORTAL_DIR="$XDG_RUNTIME_DIR/portals"
pipewire >"$out/pipewire.log" 2>&1 &
sleep 0.5
wireplumber >"$out/wireplumber.log" 2>&1 &
sleep 0.5

start_comp "" NEXUS_TEST_CAPTURE=0
env WAYLAND_DISPLAY="$sock" "$bin/nexus-portal" >"$out/portal.log" 2>&1 &
portal_pid=$!
env WAYLAND_DISPLAY="$sock" /usr/libexec/xdg-desktop-portal >"$out/xdp.log" 2>&1 &
sleep 1.5
# Draws again for every frame it is offered.
env WAYLAND_DISPLAY="$sock" weston-simple-shm >"$out/moving.log" 2>&1 &
moving_pid=$!
sleep 1

mkfifo "$XDG_RUNTIME_DIR/a.in"
python3 "$root/tools/dev/smoke/portal_client.py" share 1 0 \
    <"$XDG_RUNTIME_DIR/a.in" >"$out/client.log" 2>&1 &
exec {to}>"$XDG_RUNTIME_DIR/a.in"
sleep 3
key Return
wait_for "$out/client.log" '^node '
read -r _ node _ <<<"$(grep '^node ' "$out/client.log")"
grep '^node ' "$out/client.log"

# A reader that counts what arrives every ten seconds, keeping nothing.
cat >"$XDG_RUNTIME_DIR/count.py" <<'PY'
import sys, time
got, since = 0, time.monotonic()
while chunk := sys.stdin.buffer.read1(65536):
    got += len(chunk)
    if time.monotonic() - since >= 10:
        print(got // 640, flush=True)
        got, since = got % 640, time.monotonic()
PY
echo "count $out/count.log $XDG_RUNTIME_DIR/count.py" >&"$to"
wait_for "$out/client.log" '^streaming$'

comp_start="" portal_start=""
for ((t = 30; t <= seconds; t += 30)); do
    sleep 30
    c=$(pss "$comp_pid") p=$(pss "$portal_pid")
    echo "t=${t}s comp=${c}M portal=${p}M pictures/10s=$(tail -n 1 "$out/count.log")"
    if ((t == 60 || (seconds < 90 && t == 30))); then comp_start=$c portal_start=$p; fi
done
grown() { awk -v a="$1" -v b="$2" 'BEGIN { exit !(b - a > 8) }'; }
! grown "$comp_start" "$(pss "$comp_pid")" || fail "the window manager grew from ${comp_start}M"
! grown "$portal_start" "$(pss "$portal_pid")" || fail "the portal grew from ${portal_start}M"
[[ $(tail -n 1 "$out/count.log") -gt 100 ]] || fail "pictures stopped arriving"
pass "memory steady over ${seconds}s of sharing"

echo close >&"$to"
wait_for "$out/client.log" 'closed-by-us'
kill "$moving_pid"
sleep 2
before=$(stat_of frames)
sleep 5
[[ $(stat_of frames) == "$before" ]] || fail "frames after sharing ended: $before -> $(stat_of frames)"
pass "idle again after sharing: no frames"
stop_comp
