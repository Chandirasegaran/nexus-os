# Fakes for the pages that speak to services: private buses, dbusmock, and
# stand-ins for nmcli, CUPS and gsettings that write down what they were told.
# Sourced after lib.sh and settings.bash.
# shellcheck shell=bash
dir=$(dirname "${BASH_SOURCE[0]}")
cat >"$XDG_RUNTIME_DIR/system.conf" <<CONF
<busconfig><type>session</type><listen>unix:path=$XDG_RUNTIME_DIR/system.bus</listen>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
dbus-daemon --config-file "$XDG_RUNTIME_DIR/system.conf" --nofork >"$out/dbus.log" 2>&1 &
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system.bus"
for _ in $(seq 100); do [[ -S "$XDG_RUNTIME_DIR/system.bus" ]] && break; sleep 0.05; done

fake() { python3 -m dbusmock --system --template "$1" ${2:+--parameters "$2"} >>"$out/mock-$1.log" 2>&1 & }
fake networkmanager
fake bluez5
fake upower '{"OnBattery": true}'
fake power_profiles_daemon
fake logind
for n in timedate1 locale1 hostname1; do
    python3 -m dbusmock --system "org.freedesktop.$n" "/org/freedesktop/$n" "org.freedesktop.$n" >>"$out/mock-$n.log" 2>&1 &
done
python3 -m dbusmock --system org.freedesktop.Accounts /org/freedesktop/Accounts org.freedesktop.Accounts >>"$out/mock-accounts.log" 2>&1 &
p=org.freedesktop.impl.portal.PermissionStore
python3 -m dbusmock --session "$p" /org/freedesktop/impl/portal/PermissionStore "$p" >>"$out/mock-store.log" 2>&1 &
python3 -B "$dir/shell-quick-mocks.py" setup
python3 -B "$dir/settings-mocks.py" setup
mock() { python3 -B "$dir/settings-mocks.py" "$@"; }

stubs=$XDG_RUNTIME_DIR/stubs
calls=$out/calls.log
mkdir -p "$stubs"
: >"$calls"
stub() { # name, then the body
    printf '#!/bin/bash\necho "%s $*" >>"%s"\n%s\n' "$1" "$calls" "$2" >"$stubs/$1"
    chmod +x "$stubs/$1"
}
stub nmcli 'case "$*" in
*"show --active"*) echo "11111111-aaaa:802-11-wireless:wlan0";;
*"modify"*"connection.metered"*) echo "${@: -1}" >'"$out"'/metered;;
*connection.metered*) cat '"$out"'/metered 2>/dev/null || echo unknown;;
*ipv4.method*) echo auto;;
esac'
stub lpstat 'case "$1" in
-r) echo "scheduler is running";;
-p) [[ -e '"$out"'/removed ]] || echo "printer Desk_HP is idle.  enabled since today";;
-d) echo "system default destination: Desk_HP";;
esac'
stub lpadmin '[[ $1 != -x ]] || touch '"$out"'/removed'
stub lpoptions ''
stub lp ''
stub lpinfo 'echo "network dnssd://Office%20Jet._ipp._tcp.local/?uuid=1"'
stub gsettings 'case "$*" in
"get org.gnome.system.proxy mode") cat '"$out"'/proxy 2>/dev/null || echo "'"'"'none'"'"'";;
"set org.gnome.system.proxy mode "*) echo "'"'"'${@: -1}'"'"'" >'"$out"'/proxy;;
get*port) echo 8080;;
get*host) echo "'"'"'proxy.example'"'"'";;
esac'
export PATH="$stubs:$PATH"
told() { grep -c -- "$1" "$calls" || true; }

export NEXUS_SYSFS="$XDG_RUNTIME_DIR/sys"
for f in class/backlight/intel_backlight/type:raw class/backlight/intel_backlight/brightness:128 \
    class/backlight/intel_backlight/max_brightness:255 class/power_supply/BAT0/type:Battery \
    class/power_supply/BAT0/capacity:55 class/power_supply/BAT0/status:Discharging; do
    mkdir -p "$NEXUS_SYSFS/$(dirname "${f%:*}")"
    echo -n "${f#*:}" >"$NEXUS_SYSFS/${f%:*}"
done
export NEXUS_INPUT_DEVICES="$XDG_RUNTIME_DIR/input-devices"
printf 'N: Name="ELAN Touchpad"\nH: Handlers=mouse0 event3\n\nN: Name="USB Mouse"\nH: Handlers=mouse1 event4\n' >"$NEXUS_INPUT_DEVICES"
