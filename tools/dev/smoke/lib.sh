# Shared by the smoke scenarios. Each scenario gets its own X display, runtime
# directory and compositor, so they can run at the same time.
# shellcheck shell=bash
set -euo pipefail
# A session bus of our own, for the notification service.
[[ -n ${NEXUS_SMOKE_BUS:-} ]] || exec env NEXUS_SMOKE_BUS=1 dbus-run-session -- bash "$0" "$@"
name="$(basename "$0" .sh)"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
out="$root/.scratch/smoke/$name"
rm -rf "$out"
mkdir -p "$out"
bin="${CARGO_TARGET_DIR:-$root/target}/release"

export XDG_RUNTIME_DIR="/tmp/smoke-$name" XDG_CONFIG_HOME="/tmp/smoke-$name/config"
export LANG=C.UTF-8 LIBGL_ALWAYS_SOFTWARE=1 XCURSOR_THEME=DMZ-White
export HOME="/tmp/smoke-$name/home"
rm -rf "$XDG_RUNTIME_DIR"
mkdir -m 700 -p "$XDG_RUNTIME_DIR" "$HOME" "$XDG_CONFIG_HOME"
unset WAYLAND_DISPLAY

fail() {
    echo "FAIL [$name]: $*"
    tail -n 25 "$out"/comp*.log 2>/dev/null | grep -v ' anim ' || true
    exit 1
}
pass() { echo "PASS [$name]: $*"; }

# A display of our own.
exec 9>"$XDG_RUNTIME_DIR/displayfd"
Xvfb -noreset -displayfd 9 -screen 0 "${NEXUS_SMOKE_SCREEN:-1280x800x24}" >"$out/xvfb.log" 2>&1 &
xvfb_pid=$!
for _ in $(seq 100); do [[ -s "$XDG_RUNTIME_DIR/displayfd" ]] && break; sleep 0.1; done
export DISPLAY=":$(head -n 1 "$XDG_RUNTIME_DIR/displayfd")"
for _ in $(seq 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT

# wait_for FILE REGEX [COUNT]: up to 15 s.
wait_for() {
    for _ in $(seq 150); do
        [[ $(grep -cE "$2" "$1" 2>/dev/null || true) -ge ${3:-1} ]] && return 0
        sleep 0.1
    done
    fail "timed out waiting for '$2' in $1"
}

# For scenarios that type a password on the lock screen. The lock program repeats
# a held key itself, and while it draws its first pictures on a busy machine it
# can read a release after the repeat delay: one tap then types twice. So the
# delay is set to the longest there is. Put this in the settings file.
late_repeat=$'[keyboard]\nrepeat_delay = 2000\n'
tap_only() { mkdir -p "$XDG_CONFIG_HOME/nexus"; printf %s "$late_repeat" >"$XDG_CONFIG_HOME/nexus/settings.toml"; }

comp_pid=""
log=""
start_comp() { # extra env...
    log="$out/comp${1:+-$1}.log"
    shift || true
    env NEXUS_DEBUG_FRAMES=1 RUST_LOG=info,nexus_comp=debug,smithay=warn NEXUS_TEST_INPUT=1 NEXUS_TEST_CAPTURE=1 "$@" \
        "$bin/nexus-comp" >"$log" 2>&1 &
    comp_pid=$!
    wait_for "$log" 'ready socket='
    sock=$(sed -n 's/.*ready socket=\([^ ]*\).*/\1/p' "$log")
    export NEXUS_SOCKET="$XDG_RUNTIME_DIR/nexus-$sock.sock"
    grep -q NEXUS_XWAYLAND=0 <<<"$*" || wait_for "$log" 'xwayland ready|no X11 support'
    xdotool mousemove 640 400
    xdotool windowfocus --sync "$(xdotool search --name '^NexusOS$' | head -n 1)" 2>/dev/null || true
    sleep 0.3
}
stop_comp() {
    kill -TERM "$comp_pid"
    wait "$comp_pid" || fail "compositor did not exit cleanly"
    ! grep -q panicked "$log" || fail "a panic was logged"
}
# Only call with &: exec makes $! the program itself.
client() { exec env WAYLAND_DISPLAY="$sock" "$@"; }
alive() { kill -0 "$comp_pid" 2>/dev/null || fail "compositor died: $1"; }
msg() { "$bin/nexus-msg" "$@"; }

# field ID KEY: one property of a window, e.g. `field 1 state`.
field() {
    msg windows | python3 -c '
import json, sys
w = [w for w in json.load(sys.stdin)["windows"] if w["id"] == int(sys.argv[1])]
if not w: sys.exit("no such window")
v = w[0]
for k in sys.argv[2].split("."): v = v[k]
print(str(v).lower() if isinstance(v, bool) else v)' "$1" "$2"
}
stat_of() { msg stats | python3 -c 'import json,sys; v=json.load(sys.stdin)["stats"][sys.argv[1]]; print(str(v).lower() if isinstance(v,bool) else v)' "$1"; }
# expect WHAT WANT COMMAND...: retry until the command prints WANT.
expect() {
    local what="$1" want="$2" got=""
    shift 2
    for _ in $(seq 50); do
        got=$("$@" 2>/dev/null || true)
        [[ "$got" == "$want" ]] && return 0
        sleep 0.1
    done
    fail "$what: wanted '$want', got '$got'"
}
rect() { echo "$(field "$1" rect.x) $(field "$1" rect.y) $(field "$1" rect.w) $(field "$1" rect.h)"; }

# open_foot ID [args...]: a terminal that stays put.
open_foot() {
    local id="$1"
    shift
    env WAYLAND_DISPLAY="$sock" foot -o cursor.blink=no "$@" >"$out/foot$id.log" 2>&1 &
    foot_pid=$!
    wait_for "$log" "window opened id=$id "
    sleep 0.5
}

shot() { import -window root "$out/$1.png"; }
differ() { compare -metric AE "$out/$1.png" "$out/$2.png" null: 2>&1 | awk '{printf "%d", $1}' || true; }
# differ_in GEOMETRY A B: differing pixels inside one region of two shots.
differ_in() {
    convert "$out/$2.png" -crop "$1" +repage "$out/crop-a.png"
    convert "$out/$3.png" -crop "$1" +repage "$out/crop-b.png"
    local n
    n=$(compare -metric AE "$out/crop-a.png" "$out/crop-b.png" null: 2>&1) || true
    [[ $n =~ ^[0-9]+(\.[0-9]+)?(e\+?[0-9]+)?$ ]] || fail "cannot compare $2 and $3: $n"
    awk -v n="$n" 'BEGIN { printf "%d", n }'
}
pixel() { convert "$out/$1.png" -format "%[hex:p{$2,$3}]" info:; }
key() { xdotool key --clearmodifiers "$@"; sleep 0.15; }
move() { xdotool mousemove "$1" "$2"; sleep 0.05; }
# drag FROM_X FROM_Y TO_X TO_Y [shot name, taken before release]
drag() {
    move "$1" "$2"
    xdotool mousedown 1
    sleep 0.15
    move $((($1 + $3) / 2)) $((($2 + $4) / 2))
    move "$3" "$4"
    sleep 0.45
    [[ -z ${5:-} ]] || shot "$5"
    xdotool mouseup 1
    sleep 0.45
}
click() { move "$1" "$2"; xdotool click 1; sleep 0.3; }
pss() { awk '/^Pss:/ {printf "%.1f", $2 / 1024}' "/proc/$1/smaps_rollup"; }

# The shell, with stand-ins that only record what would be opened.
shell_pid=""
start_shell() { # extra env...
    mkdir -p "$XDG_RUNTIME_DIR/bin"
    printf '#!/bin/sh\necho "$@" >>"%s/opened.log"\n' "$out" >"$XDG_RUNTIME_DIR/bin/xdg-open"
    chmod +x "$XDG_RUNTIME_DIR/bin/xdg-open"
    env WAYLAND_DISPLAY="$sock" NEXUS_SESSION_DRYRUN=1 NEXUS_DEBUG_SEARCH=1 \
        PATH="$XDG_RUNTIME_DIR/bin:$PATH" "$@" "$bin/nexus-shell" >>"$out/shell.log" 2>&1 &
    shell_pid=$!
    # On a busy machine the bars come late: wait for the strips they take.
    local taken
    for _ in $(seq 50); do
        taken=$(msg outputs 2>/dev/null | python3 -c '
import json, sys
print(any(o["work_area"] != o["rect"] for o in json.load(sys.stdin)["outputs"]))' 2>/dev/null) || break
        [[ $taken == False ]] || break
        sleep 0.2
    done
    sleep 2
    kill -0 "$shell_pid" || { cat "$out/shell.log"; fail "nexus-shell exited"; }
}
# colour SHOT X Y: the RGB of one pixel.
colour() { pixel "$1" "$2" "$3" | cut -c1-6; }
# see X Y RRGGBB WHAT: wait until the screen shows that colour there.
see() {
    for _ in $(seq 40); do
        shot see
        [[ $(colour see "$1" "$2") == "$3" ]] && return 0
        sleep 0.1
    done
    fail "$4: ($1,$2) is $(colour see "$1" "$2"), wanted $3"
}
gone() { # X Y RRGGBB WHAT
    for _ in $(seq 40); do
        shot see
        [[ $(colour see "$1" "$2") != "$3" ]] && return 0
        sleep 0.1
    done
    fail "$4: ($1,$2) is still $3"
}
text_in() { xdotool type --delay 40 "$1"; sleep 0.4; }
