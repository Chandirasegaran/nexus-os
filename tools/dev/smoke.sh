#!/usr/bin/env bash
# End-to-end check of nexus-comp and nexus-shell on a virtual X server.
# Run inside the build container:  tools/dev/run.sh tools/dev/smoke.sh
# Screenshots and logs land in .scratch/smoke/ (git-ignored).
set -euo pipefail
cd "$(dirname "$0")/../.."
out="$PWD/.scratch/smoke"
rm -rf "$out"
mkdir -p "$out"
[[ -f /.dockerenv ]] || { echo "run this inside the container (tools/dev/run.sh)"; exit 2; }

export XDG_RUNTIME_DIR=/tmp/smoke-rt LANG=C.UTF-8 LIBGL_ALWAYS_SOFTWARE=1
mkdir -m 700 -p "$XDG_RUNTIME_DIR"
unset WAYLAND_DISPLAY
bin="${CARGO_TARGET_DIR:-target}/release"

fail() {
    echo "FAIL: $*"
    tail -n 30 "$out"/*.log 2>/dev/null || true
    exit 1
}
pass() { echo "PASS: $*"; }

echo "== build (release)"
cargo build -q --release -p nexus-shell --features wgpu
cp "$bin/nexus-shell" /tmp/nexus-shell-wgpu
cargo build -q --release -p nexus-shell -p nexus-comp

Xvfb :99 -screen 0 1280x800x24 >"$out/xvfb.log" 2>&1 &
export DISPLAY=:99
for _ in $(seq 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done

# wait_for FILE REGEX [COUNT]: up to 10 s.
wait_for() {
    for _ in $(seq 100); do
        [[ $(grep -cE "$2" "$1" 2>/dev/null) -ge ${3:-1} ]] && return 0
        sleep 0.1
    done
    fail "timed out waiting for '$2' in $1"
}
shot() { import -window root "$out/$1.png"; }
# Number of pixels that differ between two screenshots.
differ() { compare -metric AE "$out/$1.png" "$out/$2.png" null: 2>&1 | awk '{printf "%d", $1}' || true; }
pixel() { convert "$out/$1.png" -format "%[hex:p{$2,$3}]" info:; }

comp_pid=""
start_comp() { # logfile, extra env...
    local log="$1"
    shift
    env NEXUS_DEBUG_FRAMES=1 RUST_LOG=info,nexus_comp=debug,smithay=warn "$@" \
        "$bin/nexus-comp" >"$log" 2>&1 &
    comp_pid=$!
    wait_for "$log" 'ready socket='
    sock=$(sed -n 's/.*ready socket=\([^ ]*\).*/\1/p' "$log")
}
stop_comp() {
    kill -TERM "$comp_pid"
    wait "$comp_pid" || fail "compositor did not exit cleanly"
}
# Only call with &: exec makes $! the program itself, not a subshell.
client() { exec env WAYLAND_DISPLAY="$sock" "$@"; }
alive() { kill -0 "$comp_pid" 2>/dev/null || fail "compositor died: $1"; }

# --- open, close and survival, with motion slowed so it can be photographed
echo "== window open/close"
log="$out/comp-slow.log"
start_comp "$log" NEXUS_MOTION_SLOW=10
sleep 0.5
shot empty
client foot -o cursor.blink=no >"$out/foot1.log" 2>&1 &
foot1=$!
wait_for "$log" 'window opened id=1'
sleep 0.15
shot opening
sleep 2.5
shot open
(($(differ empty open) > 100000)) || fail "foot window did not appear"
pass "foot window appears ($(differ empty open) pixels changed)"
(($(differ opening open) > 1000)) || fail "no visible open animation"

kill -KILL "$foot1"
wait_for "$log" 'window closed id=1'
sleep 0.3
shot closing
sleep 2
shot closed
alive "after client SIGKILL"
pass "compositor survived SIGKILL of its client"
(($(differ closing open) > 1000)) || fail "close animation not visible (same as open)"
(($(differ closing empty) > 1000)) || fail "close animation not visible (already empty)"
(($(differ closed empty) == 0)) || fail "window left something behind after closing"
pass "open and close animations visible mid-way; screen returns to empty"
for kind in open close; do
    n=$(grep -c "anim id=1 kind=\"$kind\"" "$log") || true
    ((n >= 10)) || fail "only $n '$kind' animation frames logged"
    echo "   $kind: $n frames, e.g. $(grep "kind=\"$kind\"" "$log" | sed -n '5p' | sed 's/.*anim //')"
done

client foot -o cursor.blink=no >"$out/foot2.log" 2>&1 &
foot2=$!
wait_for "$log" 'window opened id=2'
sleep 2.5
alive "opening a second client"
shot second
(($(differ empty second) > 100000)) || fail "second client did not appear"
pass "a second client opens"

# Input, sent through X to the nested window.
read -r wx wy < <(sed -n 's/.*window opened id=2 .*loc=Point.*x: \([0-9]*\), y: \([0-9]*\).*/\1 \2/p' "$log")
drag() { # from-x from-y dx dy
    xdotool mousemove "$1" "$2" mousedown 1
    sleep 0.2
    xdotool mousemove $(($1 + $3)) $(($2 + $4))
    sleep 0.2
    xdotool mouseup 1
    sleep 0.5
}
xdotool mousemove 5 5
xdotool windowfocus --sync "$(xdotool search --name NexusOS | head -n 1)"
drag $((wx + 100)) $((wy - 16)) 150 80
shot dragged
[[ $(pixel dragged $((wx + 151)) $((wy + 80 - 31))) == EDF2EC* ]] || fail "title bar drag did not move the window"
xdotool keydown super
drag $((wx + 350)) $((wy + 280)) -150 -80
xdotool keyup super
shot dragged-back
(($(differ second dragged-back) == 0)) || fail "Super+drag did not move the window back"
pass "title bar drag and Super+drag move the window"
xdotool key alt+F4
wait_for "$log" 'window closed id=2'
pass "Alt+F4 closes the focused window"
wait "$foot2" 2>/dev/null || true
stop_comp
pass "compositor exits cleanly on SIGTERM"

# --- idle: nothing moves, nothing is drawn
echo "== idle"
log="$out/comp-idle.log"
start_comp "$log"
client foot -o cursor.blink=no >"$out/foot3.log" 2>&1 &
foot3=$!
wait_for "$log" 'window opened id=1'
sleep 3
before=$(grep -c 'frames/s=' "$log")
ticks() { awk '{print $14 + $15}' "/proc/$comp_pid/stat"; }
cpu0=$(ticks)
wait_for "$log" 'frames/s=' $((before + 6))
cpu1=$(ticks)
frames=$(grep 'frames/s=' "$log" | sed -n "$((before + 2)),$((before + 6))p" |
    sed 's/.*frames\/s=\([0-9]*\).*/\1/' | awk '{s += $1} END {print s}')
echo "   rendered frames over 5 s idle: $frames; compositor CPU ticks: $((cpu1 - cpu0)) (of 100/s)"
((frames <= 1)) || fail "compositor redraws while idle"
pass "idle"
kill "$foot3"
stop_comp

# --- task bar, exclusive zone, memory
echo "== task bar"
log="$out/comp-bar.log"
start_comp "$log"
client "$bin/nexus-shell" >"$out/shell.log" 2>&1 &
shell_pid=$!
sleep 3
kill -0 "$shell_pid" || fail "nexus-shell exited"
shot bar
# Rail colour at both bottom corners, wallpaper above.
[[ $(pixel bar 2 797) == 153A30* && $(pixel bar 1277 742) == 153A30* ]] || fail "no bar at the bottom"
[[ $(pixel bar 2 737) == 417A68* ]] || fail "bar is taller than 60 px"
pass "task bar shows at the bottom"

client foot -m -o cursor.blink=no >"$out/foot4.log" 2>&1 &
foot4=$!
wait_for "$log" 'maximized id=1 width=1280 height=708'
sleep 1.5
shot maximized
[[ $(pixel maximized 640 700) != 417A68* ]] || fail "window is not maximized"
(($(compare -metric AE <(convert "$out/bar.png" -crop 400x60+0+740 png:-) \
    <(convert "$out/maximized.png" -crop 400x60+0+740 png:-) null: 2>&1 | awk '{printf "%d",$1}') == 0)) ||
    fail "maximized window covers the task bar"
pass "maximized window stops above the task bar"

echo "== memory (release, software drawing, one maximized foot)"
pss() { awk '/^Pss:/ {printf "%.1f", $2 / 1024}' "/proc/$1/smaps_rollup"; }
echo "   PSS nexus-comp:  $(pss "$comp_pid") MB (GL via llvmpipe)"
echo "   PSS nexus-shell: $(pss "$shell_pid") MB (tiny-skia)"
kill "$foot4" "$shell_pid"
wait "$foot4" "$shell_pid" 2>/dev/null || true
sleep 1
alive "after the shell went away"

client env ICED_BACKEND=wgpu /tmp/nexus-shell-wgpu >"$out/shell-wgpu.log" 2>&1 &
shell_pid=$!
sleep 6
if kill -0 "$shell_pid" 2>/dev/null; then
    shot bar-wgpu
    if [[ $(pixel bar-wgpu 2 797) == 153A30* ]] && grep -q vulkan_lvp "/proc/$shell_pid/maps"; then
        echo "   PSS nexus-shell: $(pss "$shell_pid") MB (wgpu on lavapipe, software Vulkan)"
    else
        echo "   wgpu shell is running but did not draw with software Vulkan"
    fi
    kill "$shell_pid"
else
    echo "   wgpu shell does not run under software Vulkan:"
    tail -n 5 "$out/shell-wgpu.log"
fi
stop_comp

if grep -q "panicked" "$out"/*.log; then fail "a panic was logged"; fi
echo "ALL SMOKE TESTS PASSED"
