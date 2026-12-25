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
