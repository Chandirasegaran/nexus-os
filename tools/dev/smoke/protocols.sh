#!/usr/bin/env bash
# Globals, clipboard, screen capture, shell actions, layouts, lock.
source "$(dirname "$0")/lib.sh"

mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[keyboard]\nlayout = "us,de"\n[bindings]\n"super+g" = "weather-test"\n' >"$XDG_CONFIG_HOME/nexus/shortcuts.toml"
printf '#!/bin/sh\n[ -e %q ] && exec sleep 600\necho $$ >%q\nexec swaylock -c 112233\n' "$out/lock.pid" "$out/lock.pid" >"$out/locker.sh"
chmod +x "$out/locker.sh"
start_comp "" NEXUS_LOCKER="$out/locker.sh"
WAYLAND_DISPLAY=$sock wayland-info >"$out/info.log" 2>&1
for g in xdg_wm_base zwlr_layer_shell_v1 zwlr_screencopy_manager_v1 zwlr_data_control_manager_v1 \
    ext_data_control_manager_v1 zwp_primary_selection_device_manager_v1 xdg_activation_v1 \
    zwp_pointer_constraints_v1 zwp_relative_pointer_manager_v1 zwp_pointer_gestures_v1 \
    ext_idle_notifier_v1 zwp_idle_inhibit_manager_v1 zwp_text_input_manager_v3 \
    zwp_input_method_manager_v2 zwp_virtual_keyboard_manager_v1 wp_presentation \
    wp_single_pixel_buffer_manager_v1 ext_foreign_toplevel_list_v1 \
    zxdg_exporter_v2 wp_security_context_manager_v1 wp_cursor_shape_manager_v1 \
    zwp_keyboard_shortcuts_inhibit_manager_v1 wp_fractional_scale_manager_v1; do
    grep -q "'$g'" "$out/info.log" || fail "missing global $g"
done
! grep -q "'ext_session_lock_manager_v1'" "$out/info.log" || fail "any program could lock"
pass "all expected globals are offered, the lock one to nobody"

WAYLAND_DISPLAY=$sock timeout 10 "$bin/examples/chaos" sandbox >"$out/sandbox.log" 2>&1 || fail "sandbox client"
grep -qx xdg_wm_base "$out/sandbox.log" || fail "sandboxed client sees no shell"
for g in zwlr_layer_shell_v1 zwlr_screencopy_manager_v1 zwlr_data_control_manager_v1 \
    ext_data_control_manager_v1 zwp_virtual_keyboard_manager_v1 zwp_input_method_manager_v2 \
    ext_session_lock_manager_v1 ext_foreign_toplevel_list_v1 wp_security_context_manager_v1; do
    ! grep -qx "$g" "$out/sandbox.log" || fail "sandboxed client can see $g"
done
pass "privileged protocols are hidden from sandboxed clients"

echo "nexus clipboard" | WAYLAND_DISPLAY=$sock wl-copy
[[ $(WAYLAND_DISPLAY=$sock timeout 5 wl-paste) == "nexus clipboard" ]] || fail "clipboard"
echo "primary" | WAYLAND_DISPLAY=$sock wl-copy --primary
[[ $(WAYLAND_DISPLAY=$sock timeout 5 wl-paste --primary) == primary ]] || fail "primary selection"
pass "clipboard and primary selection (data control)"

msg subscribe >"$out/events.log" &
sleep 0.3
key super
key super+v
key super+period
key super+shift+s
key Print
key super+s
key super+g
key XF86AudioRaiseVolume
wait_for "$out/events.log" '"name":"volume-up"'
for a in start clipboard-history emoji snip search weather-test volume-up; do
    grep -q "\"name\":\"$a\"" "$out/events.log" || fail "no '$a' action"
done
[[ $(grep -c '"name":"snip"' "$out/events.log") == 1 ]] || fail "Win+Shift+S should snip once"
[[ $(grep -c '"name":"snip-screen"' "$out/events.log") == 1 ]] || fail "Print should snip the screen once"
[[ $(grep -c '"name":"start"' "$out/events.log") == 1 ]] || fail "Win used with a key opened Start"
pass "Win alone and phase 2+ shortcuts reach the shell; custom binding works"

[[ $(stat_of layout) == *English* ]] || fail "first layout: $(stat_of layout)"
key super+space
[[ $(stat_of layout) == *German* ]] || fail "Win+Space: $(stat_of layout)"
key super+space
pass "Win+Space cycles keyboard layouts"

printf '[bindings]\n"super+g" = "after-reload"\nnot toml' >"$XDG_CONFIG_HOME/nexus/shortcuts.toml"
msg reload-config >/dev/null
alive "bad config"
wait_for "$log" 'bad shortcuts.toml'
pass "a bad config file is reported and defaults stay"

open_foot 1
move 5 700
sleep 0.5
WAYLAND_DISPLAY=$sock timeout 10 grim "$out/grim-full.png" || fail "grim"
WAYLAND_DISPLAY=$sock timeout 10 grim -g "0,0 200x100" "$out/grim-region.png" || fail "grim region"
[[ $(identify -format %wx%h "$out/grim-full.png") == 1280x800 ]] || fail "grim size"
[[ $(identify -format %wx%h "$out/grim-region.png") == 200x100 ]] || fail "grim region size"
move 5 700
shot screen
n=$(compare -metric AE -fuzz 3% "$out/screen.png" "$out/grim-full.png" null: 2>&1 | awk '{printf "%d",$1}' || true)
((n < 2000)) || fail "grim differs from the screen in $n pixels"
pass "grim captures the output and a region (matches the screen, $n pixels differ)"

# The compositor starts its own lock program; here one that runs only once.
msg action lock >/dev/null
expect "lock" true stat_of locked
sleep 1
shot locked
[[ $(pixel locked 100 100) == 112233* ]] || fail "lock surface not shown: $(pixel locked 100 100)"
key alt+F4
sleep 0.3
expect "shortcuts are off while locked" 1 stat_of windows
kill -KILL "$(cat "$out/lock.pid")"
sleep 0.7
shot lock-died
expect "still locked" true stat_of locked
# Nothing but the dark bars' colour on the whole screen, the pointer aside.
other=$(convert "$out/lock-died.png" -depth 8 -fill black -opaque "#0B1915" -fill white +opaque black \
    -format '%[fx:int(mean*w*h+0.5)]' info:)
((other < 1500)) || fail "content visible after the lock client died: $other pixels, $(pixel lock-died 640 400)"
alive "lock client died"
pass "session lock holds, and stays when the lock client is killed"
stop_comp
