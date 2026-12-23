# The fake services for shell-quick.sh: private buses, a real PipeWire with
# null sinks, and two players. Sourced after lib.sh.
# shellcheck shell=bash
mocks="$root/tools/dev/smoke/shell-quick-mocks.py"
mock() { python3 -B "$mocks" "$@"; }

cat >"$XDG_RUNTIME_DIR/system.conf" <<CONF
<busconfig><type>session</type><listen>unix:path=$XDG_RUNTIME_DIR/system.bus</listen>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
dbus-daemon --config-file "$XDG_RUNTIME_DIR/system.conf" --nofork >"$out/dbus.log" 2>&1 &
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system.bus"
for _ in $(seq 100); do [[ -S "$XDG_RUNTIME_DIR/system.bus" ]] && break; sleep 0.05; done

fake() { # template [parameters]; sets fake_pid
    python3 -m dbusmock --system --template "$1" ${2:+--parameters "$2"} >>"$out/mock-$1.log" 2>&1 &
    fake_pid=$!
}
fake networkmanager
nm_pid=$fake_pid
fake bluez5
fake upower '{"OnBattery": true}'
fake power_profiles_daemon
fake logind
mock setup

export NEXUS_SYSFS="$XDG_RUNTIME_DIR/sys" NEXUS_SOUNDS="$root/assets/sounds"
export XDG_STATE_HOME="$HOME/.local/state"
for f in class/backlight/intel_backlight/type:raw class/backlight/intel_backlight/brightness:128 \
    class/backlight/intel_backlight/max_brightness:255; do
    mkdir -p "$NEXUS_SYSFS/$(dirname "${f%:*}")"
    echo -n "${f#*:}" >"$NEXUS_SYSFS/${f%:*}"
done

for p in pipewire wireplumber pipewire-pulse; do
    "$p" >>"$out/$p.log" 2>&1 &
    sleep 0.7
done
for _ in $(seq 100); do pactl info >/dev/null 2>&1 && break; sleep 0.1; done
sink() { # name description extra
    pactl load-module module-null-sink "sink_name=$1" \
        "sink_properties=node.always-process=true node.description=$2 ${3:-}" >/dev/null
}
sink speakers Speakers
sink headphones Headphones device.form_factor=headphone
pactl set-default-sink speakers
pactl set-sink-volume speakers 40%

# A cover, and two players.
convert -size 96x96 gradient:'#1A8F6B-#153A30' "$HOME/cover.png"
player() { python3 -B "$root/crates/nexus-system/tests/smoke/fake_player.py" "$1" "$2" "file://$HOME/cover.png" >>"$out/player.log" 2>&1 & }
player one "First song"

# A terminal with actions of its own, to see them in the task bar menu.
mkdir -p "$HOME/.local/share/applications"
cat >"$HOME/.local/share/applications/foot.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Foot
Exec=foot -o cursor.blink=no
Icon=foot
Actions=new-window;hold;

[Desktop Action new-window]
Name=New Window
Exec=foot -o cursor.blink=no -T fresh

[Desktop Action hold]
Name=New Tab
Exec=foot -o cursor.blink=no -T action
DESKTOP
