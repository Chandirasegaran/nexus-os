#!/usr/bin/env bash
# The move from the cover to the password, with the wallpaper faded by the
# window manager: nothing of the desktop shows through, in the middle of it
# either, nor when the lock program is killed there.
source "$(dirname "$0")/lib.sh"
export USER=root
command -v wayland-info >/dev/null || echo "SKIP [$name]: wayland-info is missing: who sees the fade is not tested"

magenta() {
    convert "$out/$1.png" -fill black +opaque '#FF00FF' -fill white -opaque '#FF00FF' \
        -format '%[fx:int(mean*w*h)]' info:
}
hidden() { shot "$1"; [[ $(magenta "$1") == 0 ]] || fail "$2: the desktop shows ($1.png)"; }
locker() { pgrep -n -x nexus-lock || true; }

# Long enough to take pictures in the middle.
start_comp "" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0 NEXUS_TURN_MS=4000
if command -v wayland-info >/dev/null; then
    ! WAYLAND_DISPLAY=$sock wayland-info | grep -q wp_alpha_modifier_v1 ||
        fail "any program is offered the fade"
    pass "no other program is offered the fade"
fi
open_foot 1 -o colors.background=ff00ff --maximized
move 640 400
sleep 0.5
shot before
[[ $(magenta before) -gt 100000 ]] || fail "the test window is not magenta"

msg action lock >/dev/null
expect "lock" true stat_of locked
sleep 2
hidden cover "the cover"
grep -q "drawn by the graphics card" "$log" || fail "the window manager does not draw the wallpaper"
key Return
sleep 0.8
hidden early "early in the move"
sleep 1
hidden middle "in the middle of the move"
sleep 3.5
hidden password "the password"
(($(differ cover middle) > 100000 && $(differ middle password) > 100000)) || fail "the middle picture is one of the ends"
pass "the move shows nothing of the desktop: cover, early, middle, password.png"

key Escape
sleep 1.2
kill -KILL "$(locker)"
for i in $(seq 8); do hidden "killed$i" "lock program killed in the middle of the move"; done
sleep 3
hidden again "after it was started again"
expect "still locked" true stat_of locked
alive "after ending the lock program in the middle of the move"
pass "killed in the middle of the move: the screen stays covered"
stop_comp

# "Larger text" draws the window larger, not the wallpaper.
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = true\ntext_scale = 1.25\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
start_comp large NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
msg action lock >/dev/null
expect "lock" true stat_of locked
sleep 2
key Return
sleep 2
shot large
(($(differ_in 200x200+0+300 password large) < 2000 && $(differ_in 200x200+1080+300 password large) < 2000)) ||
    fail "with larger text the wallpaper is not where it was (large.png)"
pass "with larger text the wallpaper still fills the screen"
stop_comp
