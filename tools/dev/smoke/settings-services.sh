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
is "the old page id is now the category" network 'a["page"]'
is "network pages" true '"page:wifi" in r and "page:vpn" in r'
expect "their values" "Not connected" st "r['page:wifi']['value']"

# The home page: a tile for each thing that says how it is, and they open.
key alt+Left
is "home" home 'a["page"]'
is "network tile" "Wi-Fi|Not connected" 'r["tile:wifi"]["value"]'
is "Bluetooth tile" "Buds|70 % battery" 'r["tile:bluetooth"]["value"]'
expect "battery tile" 55 st "r['tile:power']['value'].split()[0]"
sleep 1
shot home
at tile:power
is "a tile opens its page" power 'a["page"]'
expect "the battery's day is drawn" Battery st 'a["head"]'
sleep 0.5
shot power
at_path() { local x y; read -r x y < <(st "'%d %d' % tuple(a['path'])"); click_in "$x" "$y"; }
at_path
is "up to System" system 'a["page"]'
pass "home tiles, a tile's page, the battery's day"

go wifi wifi
key space
expect "Wi-Fi off reaches NetworkManager" false wifi
value "the row follows" off wifi
key space
expect "Wi-Fi on" true wifi
go wifi metered
key space
expect "metered" 1 told "connection.metered yes"
value "metered shows" on metered
go proxy proxy
key Right
expect "proxy by hand" 1 told "proxy mode manual"
is "its server row" true '"proxy-server" in r'
pass "network: Wi-Fi, metered and proxy reach their services"

go mouse tap
key space
kept "tap to click off" false touchpad tap
go mouse touchpad-scroll
key Right
kept "two fingers scroll faster" 1.1 touchpad scroll_speed
shot touchpad
go mouse mouse-left
key space
kept "left handed" true pointer left_handed
pass "devices: touchpad, mouse"
! grep -qE 'unknown field|using defaults' "$log" || fail "the compositor did not take the settings"

go date timezone
key Return
sleep 0.3
key Down Return
expect "time zone" Europe/London mock zone
value "it shows" Europe/London timezone
go date h24
key space
kept "12-hour clock" false clock h24
go seeing contrast
key space
kept "high contrast" true appearance contrast
key space
go seeing pointer-size
key Return
sleep 0.3
key Down Return
kept "larger pointer" 32 pointer size
pass "time and accessibility"

go camera camera
value "the app may use it" on camera
key space
value "and now may not" off camera
pass "privacy: camera permission"

go account account-name
value "the name from AccountsService" "Test Person" account-name
key Return
is "asks the name" true 'a["sheet"] is not None'
key ctrl+a
xdotool type --delay 20 "New Name"
key Return
value "and changes it" "New Name" account-name
pass "account: the name goes to AccountsService"

# Every row that search knows is on the page it says, and can be gone to.
python3 -I - "$root/crates/nexus-config/src/pages.rs" >"$out/entries" <<'PY'
import re, sys
s = open(sys.argv[1]).read()
s = s[s.index("pub const ENTRIES"):s.index("pub fn search")]
for page, row in re.findall(r'e\(\s*"([a-z]+)",\s*"([a-z0-9-]+)",', s):
    print(page, row)
PY
# Not on this made-up computer: no sound service, one screen, no fingerprint
# reader, PIN service or helper for the off switches; nor a Wi-Fi card that can
# be a hotspot, a battery with a charge limit, installed locales, a firewall, a print
# service, an encrypted disk to report, an HDR screen, a printer or a scanner; and
# no shortcut was changed that could be put back. No boot menu service, second
# screen or past update either: boot-menu.sh, arrange.sh and update.sh have those.
# The Remote desktop program is not installed: remote-desktop*.sh have its rows.
# The limit, keep and delete rows show only while time is counted: wellbeing*.sh.
absent=" news undo boot-time boot-last boot-look boot-large boot-older boot-safe boot-words boot-scan boot-restore main-screen identify hdr hdr-brightness pin-at-start pin-auto hotspot-setup arrange-move wallpaper-screen printer-paper printer-sides printer-default printer-remove scanners keys-reset arrange projection volume input input-volume meter app-volumes test system-sounds startup-sound pin finger face face-admin camera-allowed microphone-allowed location-allowed hotspot charge-limit language formats firewall encryption printer-add limits wellbeing-keep wellbeing-delete remote-on remote-account remote-generate remote-vpn "
total=0 missing=""
while read -r page row; do
    env WAYLAND_DISPLAY="$sock" "$settings" --page "$page" --row "$row" >>"$out/settings.log" 2>&1
    total=$((total + 1))
    found=false
    # What this computer lacks is not waited for.
    tries=30
    # No backup is set up here, so its page only asks where to keep one.
    lacks=false
    [[ $absent != *" $row "* && $page != backup ]] || lacks=true
    ! $lacks || tries=2
    for _ in $(seq "$tries"); do
        [[ $(st "a['page'] == '$page' and '$row' in r") == true ]] && { found=true; break; }
        sleep 0.1
    done
    $found || $lacks || missing+=" $page/$row"
done <"$out/entries"
[[ -z $missing ]] || fail "rows not shown:$missing"
pass "all $total rows of search are on their pages (less those this computer lacks)"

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
