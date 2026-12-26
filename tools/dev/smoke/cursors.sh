#!/usr/bin/env bash
# Every pointer shape of wp_cursor_shape_v1 has a picture in the theme we ship;
# the busy circle turns, and costs nothing once it is gone.
source "$(dirname "$0")/lib.sh"

start_comp "" XCURSOR_THEME=Adwaita
mkfifo "$XDG_RUNTIME_DIR/shapes"
env WAYLAND_DISPLAY="$sock" "$bin/examples/probe" shape <"$XDG_RUNTIME_DIR/shapes" >"$out/probe.log" 2>&1 &
exec 8>"$XDG_RUNTIME_DIR/shapes"
wait_for "$out/probe.log" '^ready'
wait_for "$log" 'window opened id=1 '
sleep 0.5
x=$(($(field 1 rect.x) + 100)) y=$(($(field 1 rect.y) + 100))
move $((x + 1)) "$y"
move "$x" "$y"
wait_for "$out/probe.log" '^enter 0'

# The names in the order of the protocol's numbers, from 1.
shapes=(default context-menu help pointer progress wait cell crosshair text
    vertical-text alias copy move no-drop not-allowed grab grabbing e-resize
    n-resize ne-resize nw-resize s-resize se-resize sw-resize w-resize ew-resize
    ns-resize nesw-resize nwse-resize col-resize row-resize all-scroll zoom-in
    zoom-out)
for i in "${!shapes[@]}"; do
    echo $((i + 1)) >&8
    wait_for "$log" "pointer shape loaded icon=\"?${shapes[i]}\"? "
done
! grep -q 'no theme picture' "$log" || fail "$(grep 'no theme picture' "$log")"
pass "all ${#shapes[@]} shapes have a picture in Adwaita"

# Frames drawn in one second.
rate() {
    local a
    sleep 0.5
    a=$(stat_of frames)
    sleep 1
    echo $(($(stat_of frames) - a))
}
echo 1 >&8
(($(rate) <= 1)) || fail "the arrow draws frames"
echo 6 >&8
n=$(rate)
((n >= 10)) || fail "the busy circle does not turn: $n frames"
around="40x40+$((x - 20))+$((y - 20))"
shot wait1
sleep 0.27
shot wait2
(($(differ_in "$around" wait1 wait2) > 0)) || fail "the busy circle looks the same"
pass "the busy circle turns ($n frames a second)"
echo hide >&8
n=$(rate)
((n <= 1)) || fail "a hidden pointer draws $n frames a second"
echo 6 >&8
(($(rate) >= 10)) || fail "it does not turn again"
echo 9 >&8
n=$(rate)
((n <= 1)) || fail "after the busy circle $n frames a second are still drawn"
pass "a hidden or still pointer draws nothing"

# "Less motion": it still turns, slower.
echo 6 >&8
full=$(rate)
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\nreduce_motion = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
msg '{"cmd":"reload-config"}' >/dev/null
calm=$(rate)
((calm >= 3 && calm < full * 2 / 3)) || fail "less motion: $calm frames a second, before $full"
pass "with less motion it turns slowly ($calm against $full)"
exec 8>&-
stop_comp

# On scaled screens the whole picture shows, pixel for pixel: every solid pixel
# of the theme's arrow is where it belongs. (The point is a multiple of the
# scale, so the pointer stands on whole logical pixels.)
for at in "1 600" "1.25 600" "1.5 600" "1.75 560" "2 600"; do
    read -r scale p <<<"$at"
    start_comp "at-$scale" XCURSOR_THEME=Adwaita "NEXUS_SCALE=$scale" NEXUS_XWAYLAND=0
    move $((p + 40)) 560
    move "$p" 560
    sleep 0.5
    shot "at-$scale"
    wrong=$(convert "$out/at-$scale.png" -depth 8 rgb:- | python3 -I -c '
import struct, sys
scale, px, py = float(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3])
screen = sys.stdin.buffer.read()
d = open("/usr/share/icons/Adwaita/cursors/default", "rb").read()
want = int(24 * scale + 0.5)
toc = [struct.unpack_from("<III", d, 16 + 12 * i) for i in range(struct.unpack_from("<I", d, 12)[0])]
_, _, at = min((t for t in toc if t[0] == 0xfffd0002), key=lambda t: abs(t[1] - want))
w, h, hx, hy = struct.unpack_from("<IIII", d, at + 16)
solid = wrong = 0
for y in range(h):
    for x in range(w):
        b, g, r, a = d[at + 36 + 4 * (y * w + x):][:4]
        if a == 255:
            solid += 1
            i = 3 * ((py - hy + y) * 1280 + px - hx + x)
            wrong += max(abs(screen[i] - r), abs(screen[i + 1] - g), abs(screen[i + 2] - b)) > 3
print(wrong * 100 // solid)
' "$scale" "$p" 560)
    ((wrong == 0)) || fail "at scale $scale, $wrong % of the arrow is wrong"
    stop_comp
done
pass "the whole arrow shows at 100 to 200 %, pixel for pixel"
