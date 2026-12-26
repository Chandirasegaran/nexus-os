#!/usr/bin/env bash
# Quick settings by clicks, status icons, hardware keys and the task bar menu,
# against fake services (python3-dbusmock) and a real PipeWire with null sinks.
# Needs python3-dbusmock, pipewire, wireplumber, pulseaudio-utils and
# zbar-tools; in an image without them it says so and does nothing.
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null || ! command -v zbarimg pipewire wireplumber pactl >/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock, PipeWire or zbarimg in this image"
    exit 0
fi
source "$(dirname "$0")/shell-quick.bash"

frames() { stat_of frames; }
# Seconds in which no new minute begins.
away_from_minute() { local s=$((10#$(date +%S))); ((s < 60 - $1 - 1)) || sleep $((61 - s)); }
idle_frames() { # seconds
    away_from_minute "$1"
    local a
    a=$(frames)
    sleep "$1"
    echo $(($(frames) - a))
}
prop() { # bus name, path, interface, property (system bus)
    dbus-send --system --print-reply=literal --dest="$1" "$2" \
        org.freedesktop.DBus.Properties.Get "string:$3" "string:$4" 2>/dev/null | awk '{print $NF}'
}
player() { dbus-send --session --print-reply --dest=org.mpris.MediaPlayer2.one /org/mpris/MediaPlayer2 \
    org.freedesktop.DBus.Properties.GetAll string:org.mpris.MediaPlayer2.Player; }
playing() { player | grep -A1 '"PlaybackStatus"' | grep -oE 'Playing|Paused'; }
titled() { player | grep -c "\"$1\""; }
volume() { pactl get-sink-volume speakers | grep -oE '[0-9]+%' | head -1; }
muted() { pactl get-sink-mute speakers | awk '{print $2}'; }
red() { convert "$out/$1.png" -crop 372x700+900+40 +repage -format %c histogram:info: | grep -c C0392B || true; }
count() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }

# Places in the panel on a 1280x800 screen.
BACK=(934 82) WIFI_PAGE=(1065 88) BT_PAGE=(1240 88) HOTSPOT_PAGE=(1065 145)
DND=(970 202) DARK=(1170 202) NIGHT=(970 259) SOUND_PAGE=(1086 383)
PLAY=(1044 592) NEXT=(1090 592)
# The dots under the two pages of tiles; VPN is on the second.
PAGE_1=(1076 298) PAGE_2=(1095 298)
open_panel() {
    msg action quick-settings >/dev/null
    sleep 1.2
}
close_panel() { msg action quick-settings >/dev/null; sleep 0.8; }
page() { click "$1" "$2"; sleep 0.9; }
back() { page "${BACK[@]}"; }

start_comp
start_shell
move 640 400
sleep 3
n=$(idle_frames 4)
((n == 0)) || fail "$n frames while idle with the panel closed"
pass "idle with the services running: 0 frames in 4 s"
echo "   PSS nexus-shell: $(pss "$shell_pid") MB"

open_panel
shot light-main
ms=$(grep -oE 'quick first picture in [0-9.]+' "$out/shell.log" | head -1 | awk '{print $NF}')
echo "   panel: first picture $ms ms after it was asked for"
awk -v ms="$ms" 'BEGIN { exit !(ms > 0 && ms < 50) }' || fail "the panel took $ms ms"

# Wi-Fi: a wrong password says so, the right one joins.
page "${WIFI_PAGE[@]}"
shot light-wifi
page 975 127
text_in wrongpass1
key Return
sleep 0.8
mock wrong-password
sleep 1.2
shot light-wifi-wrong
(($(red light-wifi-wrong) > 0)) || fail "no wrong-password words"
grep -q wrongpass1 <(mock calls) || fail "NetworkManager was not given the password"
text_in goodpass12
key Return
sleep 0.8
mock join
sleep 1.5
shot light-wifi-joined
(($(red light-wifi-joined) == 0)) || fail "the wrong-password words stayed"
grep -q goodpass12 <(mock calls) || fail "the second password was not sent"
pass "Wi-Fi: wrong password is told, the right one joins"

# The service goes away and returns while its page is open.
kill "$nm_pid"
sleep 1.5
shot wifi-gone
kill -0 "$shell_pid" || fail "the shell died with NetworkManager"
fake networkmanager
nm_pid=$fake_pid
mock network
sleep 2
shot wifi-again
(($(differ_in 372x300+900+40 wifi-gone wifi-again) > 500)) || fail "the page did not follow the service back"
pass "NetworkManager restarts under the open panel"

# The list moves under the password being typed: Enter must still connect.
page 975 127
text_in halfway
mock newcomer
sleep 2
shot light-wifi-moved
text_in there12
key Return
sleep 0.8
grep -q halfwaythere12 <(mock calls) || fail "Enter did not connect after the list had moved"
pass "Wi-Fi: a list that moves keeps the password field, and Enter connects"

# "Look again": turning while it looks, then ready for a press.
page "${BACK[@]}"
page "${WIFI_PAGE[@]}"
shot wifi-looking
sleep 14
shot wifi-idle
n=$(idle_frames 2)
((n == 0)) || fail "$n frames while the Wi-Fi page rests"
asked=$(grep -c RequestScan <(mock calls) || true)
shot wifi-rest
page 1184 82
shot wifi-again-looking
(($(grep -c RequestScan <(mock calls) || true) > asked)) || fail "the button did not scan again"
pass "Wi-Fi: the button looks for networks again"
back

# Bluetooth: the battery is in the picture; Disconnect is heard.
page "${BT_PAGE[@]}"
shot light-bluetooth
buds=/org/bluez/hci0/dev_AA_BB_CC_00_11_22
page 1195 135
expect "Disconnect reaches BlueZ" false prop org.bluez "$buds" org.bluez.Device1 Connected
pass "Bluetooth: the device and its battery are listed, Disconnect works"
back

# Hotspot: the code on screen reads as the text a phone expects.
page "${HOTSPOT_PAGE[@]}"
shot light-hotspot
saved="$XDG_STATE_HOME/nexus/hotspot-name.json"
want=$(python3 -c 'import json,sys; s=json.load(open(sys.argv[1])); print("WIFI:T:WPA;S:%s;P:%s;;" % (s["ssid"], s["password"]))' "$saved")
got=$(zbarimg -q --raw "$out/light-hotspot.png" || true)
[[ $got == "$want" ]] || fail "the QR code reads '$got'"
[[ $(stat -c %a "$saved") == 600 ]] || fail "the hotspot password can be read by others"
pass "hotspot: the QR code decodes to the name and password"
back

page "${SOUND_PAGE[@]}"
shot light-sound
page 967 191
expect "output" headphones pactl get-default-sink
page 957 153
expect "output back" speakers pactl get-default-sink
pass "sound: the output is switched by a click"
back

click "${PAGE_2[@]}"
sleep 1.5
shot light-page2
sleep 0.6
page 1065 88
shot light-vpn
back
click "${PAGE_1[@]}"
sleep 0.6

page "${NIGHT[0]}" "${NIGHT[1]}" # the tile itself: toggles
expect "night light on" 4000 stat_of night_light
click "${NIGHT[@]}"
expect "night light off" 0 stat_of night_light
page 1065 259
shot light-night
back
pass "night light tile warms the screens and stops"

click "${PLAY[@]}"
expect "play" Playing playing
click "${NEXT[@]}"
expect "next song" 1 titled "Next song"
click "${PLAY[@]}"
expect "pause" Paused playing
click 944 592
expect "shuffle" true sh -c "dbus-send --session --print-reply --dest=org.mpris.MediaPlayer2.one /org/mpris/MediaPlayer2 org.freedesktop.DBus.Properties.GetAll string:org.mpris.MediaPlayer2.Player | grep -A1 '\"Shuffle\"' | grep -oE 'true|false'"
pass "song card: play, next, pause, shuffle"

move 640 400
shot bell-off
click "${DND[@]}"
sleep 0.8
shot light-dnd
(($(differ_in 200x40+960+0 bell-off light-dnd) > 40)) || fail "no crossed bell in the top bar"
grep -q 'do_not_disturb = true' "$XDG_CONFIG_HOME"/nexus*/settings.toml || fail "Do not disturb was not saved"
click "${DND[@]}"
pass "Do not disturb: the struck bell shows and goes"

click "${DARK[@]}"
sleep 1
shot dark-main
for p in "wifi ${WIFI_PAGE[*]}" "bluetooth ${BT_PAGE[*]}" "hotspot ${HOTSPOT_PAGE[*]}" \
    "sound ${SOUND_PAGE[*]}" "night 1065 259" "vpn 1065 88"; do
    read -r what x y <<<"$p"
    if [[ $what == vpn ]]; then
        click "${PAGE_2[@]}"
        sleep 0.6
    fi
    page "$x" "$y"
    shot "dark-$what"
    back
done
click "${DARK[@]}"
sleep 0.8
close_panel
n=$(idle_frames 4)
((n == 0)) || fail "$n frames after the panel closed"
pass "closed again: 0 frames in 4 s"

# Hardware keys, with the panel closed.
pactl set-sink-volume speakers 40%
sleep 0.5
key XF86AudioRaiseVolume
expect "volume up" 45% volume
xdotool keydown XF86AudioRaiseVolume
sleep 1
xdotool keyup XF86AudioRaiseVolume
# The last step may still be on its way when the key goes up: let it land, then
# it must stand still. A repeat that never stopped would be at the top by now.
sleep 0.3
held=$(volume)
((${held%\%} >= 65 && ${held%\%} < 100)) || fail "a held key stepped to $held"
sleep 1
[[ $(volume) == "$held" ]] || fail "the volume kept going after the key was let go"
shot osd-volume
key XF86AudioMute
expect "mute" yes muted
key XF86AudioMute
expect "unmute" no muted
key XF86MonBrightnessUp
expect "brightness" 140 sh -c "python3 -B '$mocks' brightness | tail -1"
key XF86AudioPlay
expect "play key" Playing playing
key XF86AudioPlay
expect "play key again" Paused playing
# Has failed now and then. Likely reason, not reproduced: the key turns on or
# off by what the shell last heard, and the second press can come before it
# has heard of the first; this waits only for the made-up NetworkManager.
key XF86RFKill
expect "airplane key" false prop org.freedesktop.NetworkManager /org/freedesktop/NetworkManager \
    org.freedesktop.NetworkManager WirelessEnabled
key XF86RFKill
expect "airplane key again" true prop org.freedesktop.NetworkManager /org/freedesktop/NetworkManager \
    org.freedesktop.NetworkManager WirelessEnabled
pass "keys: volume (held too), mute, brightness, play, airplane"

# The task bar menu of an app that has a window.
click 718 770
expect "one window" 1 count
sleep 1.5
move 718 770
xdotool click 3
sleep 0.8
shot menu
click 752 561 # New window
expect "New window" 2 count
sleep 1
click 718 770 # up to two windows now
sleep 0.3
move 718 770
xdotool click 2
expect "middle click" 3 count
sleep 1
xdotool keydown shift
click 718 770
xdotool keyup shift
expect "Shift+click" 4 count
sleep 1
grep -qE '"title":"fresh"' <(msg windows) || fail "the new-window action was not used"
pass "New window from the menu, by middle click and by Shift+click"

kill -0 "$shell_pid" || fail "the shell died"
! grep -q panicked "$out/shell.log" || fail "a panic was logged"
stop_comp
