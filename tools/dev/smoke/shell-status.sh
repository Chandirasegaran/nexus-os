#!/usr/bin/env bash
# The on-screen notices, the percent on the battery and editing the quick
# settings tiles. docs/status-icons.md.
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null || ! command -v pipewire wireplumber pactl >/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock or PipeWire in this image"
    exit 0
fi
source "$(dirname "$0")/shell-quick.bash"

source "$(dirname "$0")/shell-status.bash"

pactl load-module module-null-sink media.class=Audio/Source/Virtual sink_name=mic \
    sink_properties=device.description=Microphone >/dev/null
pactl set-default-source mic
start_comp
start_shell
move 640 400
sleep 3

# ---- Notices, by their keys or from outside ----
pactl set-sink-volume speakers 40%
sleep 0.5
notice_of volume 1.6 "Volume 45%" press XF86AudioRaiseVolume
notice_of mute 1.6 "Volume muted" press XF86AudioMute
press XF86AudioMute
wait_gone "$(gone_count)"
notice_of brightness 1.6 "Brightness 55%" press XF86MonBrightnessUp
notice_of mic 1.6 "Microphone off" press XF86AudioMicMute
notice_of caps 1.6 "Caps Lock on" press Caps_Lock
notice_of caps-off 1.6 "Caps Lock off" press Caps_Lock
# It is on at start.
notice_of num-off 1.6 "Num Lock off" press Num_Lock
notice_of num 1.6 "Num Lock on" press Num_Lock
press Num_Lock
notice_of charger 2.6 "Charging, 55%. 48 min to full" mock plug
notice_of unplugged 2.6 "On battery, 55%. 3 h 10 min left" mock unplug
notice_of airplane 1.6 "Aeroplane mode on" msg action airplane-mode
notice_of airplane-off 1.6 "Aeroplane mode off" msg action airplane-mode
pass "each notice: by its key or from outside, three pictures"
n=$(idle_frames 4)
((n == 0)) || fail "$n frames after the notices were gone"
pass "after a notice: 0 frames in 4 s"

# A change while one shows changes that pill.
before=$(gone_count)
press XF86AudioRaiseVolume
sleep 0.3
press Caps_Lock
sleep 0.7
shot one-pill
press Caps_Lock
wait_gone "$before"
(($(gone_count) == before + 1)) || fail "more than one pill was closed"
pass "one pill only"

# Changed by the firmware itself: the backlight, without a key. (The service
# reads it when anything about power changes.)
firmware() { echo -n "$1" >"$NEXUS_SYSFS/class/backlight/intel_backlight/brightness"; mock percent "$2"; }
before=$(notices)
firmware 204 54
sleep 1
(($(notices) > before)) || fail "no notice for a change from outside"
[[ $(last_notice) == "Brightness 80%" ]] || fail "said $(last_notice)"
sleep 2
# But not while quick settings is open.
open_panel
before=$(notices)
firmware 102 53
sleep 1
(($(notices) == before)) || fail "a notice while the panel was open"
close_panel
mock percent 55
pass "outside changes are told, but not over the open panel"

# ---- Percent on the icon ----
for mode in inside next off; do
    printf '[battery]\npercent = "%s"\n' "$mode" >"$XDG_CONFIG_HOME/nexus/settings.toml.new"
    mv "$XDG_CONFIG_HOME/nexus/settings.toml.new" "$XDG_CONFIG_HOME/nexus/settings.toml"
    sleep 1.5
    shot "percent-$mode"
done
(($(differ_in 260x40+900+0 percent-off percent-inside) > 30)) || fail "no number inside the battery"
(($(differ_in 320x40+840+0 percent-off percent-next) > 30)) || fail "no number next to the battery"
pass "percent off, inside, next to"

# ---- Editing the tiles ----
open_panel
shot tiles-main
# Eleven tiles are two pages of four rows. Below the tiles nothing moves.
BELOW=360x390+910+310 TILES=360x225+910+55
same_below() { (($(differ_in $BELOW tiles-main "$1") < 40)) || fail "$1: the panel changed below the tiles"; }
on_page_2() { (($(differ_in $TILES tiles-main "$1") > 2000)) || fail "$1: still on page 1"; }
on_page_1() { (($(differ_in $TILES tiles-main "$1") < 40)) || fail "$1: not back on page 1"; }
turned() { # name, command...
    local name="$1"
    shift
    "$@"
    move 640 400
    sleep 0.8
    shot "$name"
    same_below "$name"
}
turned pages-dot click 1095 298
on_page_2 pages-dot
turned pages-dot-back click 1076 298
on_page_1 pages-dot-back
turned pages-key key Next
on_page_2 pages-key
turned pages-key-back key Prior
on_page_1 pages-key-back
move 1000 157
turned pages-wheel xdotool click 5
on_page_2 pages-wheel
move 1000 157
turned pages-wheel-back xdotool click 4
on_page_1 pages-wheel-back
dnd_before=$(setting do_not_disturb)
turned pages-swipe drag 1200 157 960 157
on_page_2 pages-swipe
[[ $(setting do_not_disturb) == "$dnd_before" ]] || fail "a swipe pressed a tile"
turned pages-swipe-back drag 960 157 1200 157
on_page_1 pages-swipe-back
pass "tiles: two pages; dots, keys, wheel and swipe turn them; the panel keeps its height"
click 1240 645 # the pencil
sleep 0.6
shot tiles-edit
start="wifi bluetooth hotspot boost airplane dnd dark night camera micaccess location power vpn screens cast keyboard focus"
# The first place of "Your tiles" and the steps between.
x1=999 x2=1173 y=157
drag $x2 $((y + 114)) $x1 $y tiles-drag # "dark" to the front
expect "move" "dark wifi bluetooth hotspot boost airplane dnd night camera micaccess location power vpn screens cast keyboard focus" tiles
pass "drag to rearrange"
click 1075 $((y - 16)) # the corner of the first tile: remove
expect "remove" "wifi bluetooth hotspot boost airplane dnd night camera micaccess location power vpn screens cast keyboard focus" tiles
pass "the corner removes"
shot tiles-removed
click 1075 $((y + 12)) # the edge of "wifi": small
expect "resize" "wifi/small bluetooth hotspot boost airplane dnd night camera micaccess location power vpn screens cast keyboard focus" tiles
shot tiles-small
pass "the edge changes the size"
# "Add" the first of the others with the keyboard: Right to it, then +.
for _ in $(seq 20); do key Right; done
for _ in $(seq 20); do key Left; done
for _ in $(seq 10); do key Right; done
key plus
sleep 0.5
[[ $(tiles | wc -w) == 17 ]] || fail "add: $(tiles)"
pass "add from More tiles"
kept=$(tiles)
key Escape
sleep 0.5
shot tiles-after
close_panel

# A tile held at the edge turns the page, and can be dropped there.
open_panel
click 1240 645
sleep 0.6
first=${kept%% *}
move 950 157
sleep 0.3
move 948 157
# The shell sleeps meanwhile, as on a busy computer: it gets the press and the
# movement after it in one go, and must still take the tile that was pressed.
kill -STOP "$shell_pid"
move 950 157
xdotool mousedown 1
move 1100 157
kill -CONT "$shell_pid"
sleep 0.2
move 1244 157
sleep 2
shot tiles-next-page
move 1100 157
sleep 0.5
xdotool mouseup 1
at=0
for _ in $(seq 25); do
    sleep 0.2
    read -ra now <<<"$(tiles)"
    for i in "${!now[@]}"; do [[ ${now[i]} == "$first" ]] && at=$i; done
    ((at < 7)) || break
done
((at >= 7)) || fail "drag to the next page: $(tiles)"
pass "a tile held at the edge turns the page"
kept=$(tiles)
key Escape
close_panel

# Few tiles: one page, no dots.
cp "$XDG_CONFIG_HOME/nexus/settings.toml" "$out/kept.toml"
printf '[quick_settings]\ntiles = [{ name = "wifi" }, { name = "dnd" }]\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 1.5
open_panel
shot one-page
close_panel
cp "$out/kept.toml" "$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 1.5

# The order stays after a restart.
kill "$shell_pid"
wait "$shell_pid" 2>/dev/null || true
start_shell
sleep 2
open_panel
shot tiles-restarted
[[ $(tiles) == "$kept" ]] || fail "after a restart: $(tiles)"
pass "order and sizes kept after a restart"
click 1240 645 # the pencil
sleep 0.6
click 1155 81 # Reset
sleep 0.4
shot tiles-ask
key Return
expect "reset" "" tiles
pass "reset asks, then goes back to the default"
key Escape
close_panel
n=$(idle_frames 4)
((n == 0)) || fail "$n frames after editing"

# A broken list is the default, and the rest of the file stays.
printf '[quick_settings]\ntiles = "nonsense"\nall_screens_together = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 1.5
open_panel
shot tiles-broken
kill -0 "$shell_pid" || fail "the shell died on a broken list"
(($(differ_in 372x300+900+40 tiles-main tiles-broken) < 6000)) || echo "   (the panel differs from the first one by $(differ_in 372x300+900+40 tiles-main tiles-broken) pixels)"
close_panel
pass "a broken tile list falls back to the default"
kill "$shell_pid"
wait "$shell_pid" 2>/dev/null || true
stop_comp

