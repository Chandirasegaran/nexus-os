#!/usr/bin/env bash
# A share that is running while the screen size changes (100, 125, 150, 200 %
# and back), one begun at 125 %, and a shared window: what the other side gets
# is what the screen shows.
source "$(dirname "$0")/lib.sh"
[[ -x $bin/examples/share ]] || fail "the share example is not built"

mkdir -p "$XDG_CONFIG_HOME/nexus"
size() {
    printf '[display]\nscale = %s\n' "$1" >"$XDG_CONFIG_HOME/nexus/settings.toml"
    [[ -z $comp_pid ]] || msg reload-config >/dev/null
    sleep 2
}
size 1.0
start_comp
start_shell
# Maximized: its picture keeps the same number of pixels at every size.
open_foot 1 --maximized -o colors.background=204080 -e sh -c 'seq 1 60; sleep 600'

declare -A to
# share NAME ARGS...: a share that stays open.
share() {
    local n="$1" fd
    shift
    mkfifo "$XDG_RUNTIME_DIR/$n.in"
    env WAYLAND_DISPLAY="$sock" "$bin/examples/share" "$@" \
        <"$XDG_RUNTIME_DIR/$n.in" >"$out/$n.log" 2>&1 &
    exec {fd}>"$XDG_RUNTIME_DIR/$n.in"
    to[$n]=$fd
}
save() { # share file
    local before
    before=$(grep -c '^saved' "$out/$1.log" || true)
    echo "$out/$2.ppm" >&"${to[$1]}"
    wait_for "$out/$1.log" '^saved' $((before + 1))
    convert "$out/$2.ppm" "$out/$2.png"
    rm "$out/$2.ppm"
}
# How many pixels differ by more than a little.
apart() {
    local n
    n=$(compare -metric AE -fuzz 4% "$out/$1.png" "$out/$2.png" null: 2>&1) || true
    awk -v n="$n" 'BEGIN { printf "%d", n }'
}
failed=()
# same SHARE WHAT: the shared screen against a screenshot.
same() {
    local n=999999
    for _ in $(seq 6); do
        save "$1" "$2-shared"
        shot "$2-screen"
        if [[ $(identify -format '%wx%h' "$out/$2-shared.png") == 1280x800 ]]; then
            n=$(apart "$2-shared" "$2-screen")
        fi
        ((n < 200)) && break
        sleep 0.5
    done
    if ((n < 200)); then
        echo "  $2: the same ($n pixels apart)"
    else
        echo "  $2: DIFFERENT, $n pixels apart"
        failed+=("$2")
    fi
}
# same_window WHAT SCALE: the shared window against its place on the screen.
same_window() {
    local n=999999 x y w h crop size
    read -r x y w h <<<"$(rect 1)"
    read -r x y w h <<<"$(python3 -c 'import sys
x, y, w, h, s = map(float, sys.argv[1:])
print(*(int(v * s + 0.5) for v in (x, y, w, h)))' "$x" "$y" "$w" "$h" "$2")"
    # The share holds the program's own picture, without our title bar.
    save w "$1-shared"
    crop=$((h - $(identify -format %h "$out/$1-shared.png")))
    y=$((y + crop)) h=$((h - crop))
    for _ in $(seq 6); do
        save w "$1-shared"
        shot "$1-screen"
        size=$(identify -format '%wx%h' "$out/$1-shared.png")
        # The corners are rounded on the screen only.
        crop="$((w - 24))x$((h - 24))+12+12"
        convert "$out/$1-shared.png" -crop "$crop" +repage "$out/$1-inner.png"
        convert "$out/$1-screen.png" -crop "$((w - 24))x$((h - 24))+$((x + 12))+$((y + 12))" +repage "$out/$1-place.png"
        n=999999
        [[ $size != "${w}x$h" ]] || n=$(apart "$1-inner" "$1-place")
        ((n < 200)) && break
        sleep 0.5
    done
    rm "$out/$1-inner.png" "$out/$1-place.png"
    if ((n < 200)); then
        echo "  $1: the same ($n pixels apart, $size)"
    else
        echo "  $1: DIFFERENT, $n pixels apart, $size, on screen ${w}x$h+$x+$y"
        failed+=("$1")
    fi
}

# Inside the smallest screen (200 %), away from its corners.
move 300 200
share a screen winit
share w window foot
sleep 2
same a at-100
same_window window-100 1.0
for s in 1.25 1.5 2.0 1.0 1.25; do
    n=$(awk -v s="$s" 'BEGIN { printf "%d", s * 100 }')
    [[ ! -e $out/to-$n-screen.png ]] || n="$n-again"
    size "$s"
    same a "to-$n"
    same_window "window-$n" "$s"
done
# A share that begins at 125 %.
share b screen winit
sleep 2
same b begun-125
size 1.0
same b begun-125-to-100

((${#failed[@]} == 0)) || fail "the shared picture is not the screen: ${failed[*]}"
pass "a share follows every screen size, begun before or after, screen and window"
stop_comp
