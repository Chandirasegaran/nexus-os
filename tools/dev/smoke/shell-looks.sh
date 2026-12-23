#!/usr/bin/env bash
# Every state of the battery in the top bar, light and dark, and a slider for
# each screen with a fake ddcutil. docs/status-icons.md.
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null || ! command -v pipewire wireplumber pactl >/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock or PipeWire in this image"
    exit 0
fi
source "$(dirname "$0")/shell-quick.bash"

source "$(dirname "$0")/shell-status.bash"

start_comp
start_shell
move 640 400
sleep 3

# ---- Every state of the battery, light and dark ----
profile() {
    dbus-send --system --print-reply --dest=net.hadess.PowerProfiles /net/hadess/PowerProfiles \
        org.freedesktop.DBus.Properties.Set string:net.hadess.PowerProfiles string:ActiveProfile \
        "variant:string:$1" >/dev/null 2>&1 || true
}
look() { # name
    sleep 3.2
    shot "bar-$1"
    convert "$out/bar-$1.png" -crop 190x40+930+0 +repage "$out/bar-$1-crop.png"
}
for theme in false true; do
    for mode in off inside; do
        printf '[appearance]\ndark = %s\n[battery]\npercent = "%s"\n[notices]\ncharger = false\n' \
            "$theme" "$mode" >"$XDG_CONFIG_HOME/nexus/settings.toml"
        tag="$theme-$mode"
        mock percent 64
        look "$tag-1normal"
        mock percent 15
        look "$tag-2low"
        mock percent 45
        profile power-saver
        look "$tag-3saver"
        profile performance
        look "$tag-4fast"
        profile balanced
        mock plug
        sleep 4
        look "$tag-5charging"
        mkdir -p "$NEXUS_SYSFS/class/power_supply/BAT0"
        echo 80 >"$NEXUS_SYSFS/class/power_supply/BAT0/charge_control_end_threshold"
        mock percent 80
        mock hold
        look "$tag-6limit"
        rm "$NEXUS_SYSFS/class/power_supply/BAT0/charge_control_end_threshold"
        mock unplug
    done
done
mock percent 55
# Dark notices and tiles.
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 1.5
press XF86AudioRaiseVolume
sleep 0.7
shot dark-volume
sleep 2
mock plug
sleep 0.9
shot dark-charger
sleep 3
mock unplug
sleep 3.2
open_panel
shot dark-panel
click 1240 645
sleep 0.6
shot dark-edit
key Escape
close_panel
n=$(idle_frames 4)
((n == 0)) || fail "$n frames in the dark theme"
pass "battery states, light and dark"

kill "$shell_pid"
wait "$shell_pid" 2>/dev/null || true
stop_comp

# ---- Several screens ----
rm -f "$XDG_CONFIG_HOME/nexus/settings.toml"
mkdir -p "$XDG_RUNTIME_DIR/bin"
cat >"$XDG_RUNTIME_DIR/bin/ddcutil" <<FAKE
#!/bin/sh
echo "\$*" >>"$out/ddc.log"
case "\$*" in
"detect --terse")
    printf 'Display 1\n   I2C bus:  /dev/i2c-4\n   DRM connector:  card0-winit-2\n   Monitor:  DEL:DELL U2720Q:A\n\n'
    printf 'Display 2\n   I2C bus:  /dev/i2c-5\n   DRM connector:  card0-HDMI-A-9\n   Monitor:  DEL:DELL U2720Q:B\n' ;;
*getvcp*) echo 'VCP 10 C 40 100' ;;
*setvcp*) sleep 0.6 ;;
esac
FAKE
chmod +x "$XDG_RUNTIME_DIR/bin/ddcutil"
start_comp two NEXUS_OUTPUTS=2
start_shell
move 960 400
sleep 2
wait_for "$out/ddc.log" 'getvcp' 2
# The pointer is on the second screen: its monitor is dimmed, not the laptop's.
: >"$out/ddc.log"
for _ in $(seq 8); do press XF86MonBrightnessUp; sleep 0.05; done
[[ $(last_notice) == "Brightness 80%" ]] || fail "the notice said $(last_notice)"
sleep 0.2
shot screens-osd
sleep 3
sets=$(grep -c setvcp "$out/ddc.log")
((sets >= 1 && sets <= 4)) || fail "$sets setvcp calls for 8 presses"
[[ $(grep setvcp "$out/ddc.log" | tail -1) == "--display 1 setvcp 10 80" ]] || fail "last: $(tail -1 "$out/ddc.log")"
pass "keys dim the screen the pointer is on; only the newest value is sent ($sets calls)"
grep -q detect "$out/ddc.log" && fail "monitors are asked again and again"
move 300 400
open_panel
shot screens-main
click 333 473 # "2 more screens"
sleep 0.8
shot screens-page
pass "several screens: a slider each"
close_panel
msg action project-screen >/dev/null
sleep 1
shot screens-project
kill "$shell_pid"
wait "$shell_pid" 2>/dev/null || true
stop_comp
