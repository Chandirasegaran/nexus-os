#!/usr/bin/env bash
# Settings pages that speak to services, against fakes: each control reaches
# the service, what the service says is shown, and a refusal is said.
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock in this image"
    exit 0
fi
source "$(dirname "$0")/settings.bash"
source "$(dirname "$0")/settings-mocks.bash"
printf '[appearance]\ndark = true\n' >"$conf"
prop() { # name path interface property
    dbus-send --system --print-reply=literal --dest="$1" "$2" \
        org.freedesktop.DBus.Properties.Get "string:$3" "string:$4" 2>/dev/null | awk '{print $NF}'
}
wifi() { prop org.freedesktop.NetworkManager /org/freedesktop/NetworkManager org.freedesktop.NetworkManager WirelessEnabled; }
start_comp a
start --page network
is "network rows" true '"wifi" in r and "net:Home" in r'
go network wifi
key space
expect "Wi-Fi off reaches NetworkManager" false wifi
value "the row follows" off wifi
key space
expect "Wi-Fi on" true wifi
go network metered
key space
expect "metered" 1 told "connection.metered yes"
value "metered shows" on metered
go network proxy
key Right
expect "proxy by hand" 1 told "proxy mode manual"
is "its server row" true '"proxy-server" in r'
pass "network: Wi-Fi, metered and proxy reach their services"

go devices tap
key space
kept "tap to click off" false touchpad tap
go devices mouse-left
key space
kept "left handed" true pointer left_handed
go devices printers
is "the printer is listed" true '"printer:Desk_HP" in r'
env WAYLAND_DISPLAY="$sock" "$settings" --page devices --row printer:Desk_HP
is "on the printer" printer:Desk_HP 'a["focus"]'
key Right Return
expect "test page" 1 told "testprint"
key Right Return
is "asks before removing" true 'a["sheet"] is not None'
key Return
expect "removed" 1 told "lpadmin -x Desk_HP"
is "gone from the list" false '"printer:Desk_HP" in r'
pass "devices: touchpad, mouse, printers"
! grep -qE 'unknown field|using defaults' "$log" || fail "the compositor did not take the settings"

go time timezone
key Return
sleep 0.3
key Down Return
expect "time zone" Europe/London mock zone
value "it shows" Europe/London timezone
go time h24
key space
kept "12-hour clock" false clock h24
go accessibility contrast
key space
kept "high contrast" true appearance contrast
key space
go accessibility pointer-size
key Return
sleep 0.3
key Down Return
kept "larger pointer" 32 pointer size
pass "time and accessibility"

go privacy camera
value "the app may use it" on camera
key space
value "and now may not" off camera
pass "privacy: camera permission"

go about computer-name
key Return
is "asks the name" true 'a["sheet"] is not None'
key ctrl+a
xdotool type --delay 20 refused
key Return
sleep 0.8
value "a refusal changes nothing" nexus computer-name
key Return
key ctrl+a
xdotool type --delay 20 yoga
key Return
expect "renamed" yoga mock host
value "shown" yoga computer-name
pass "about: rename, and a refused rename changes nothing"

! grep -q panicked "$out/settings.log" || fail "a panic was logged"
quit
stop_comp
