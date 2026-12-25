#!/usr/bin/env bash
# Real programs of Debian in the app tray, for pictures. Not part of the usual
# run: it needs the network, and packages in a container that is thrown away:
#   apt-get install vlc nextcloud-desktop gir1.2-ayatanaappindicator3-0.1 gir1.2-gtk-3.0
source "$(dirname "$0")/lib.sh"
if [[ ! -x /usr/bin/vlc ]] || ! command -v nextcloud >/dev/null; then
    echo "SKIP [$name]: needs vlc and nextcloud-desktop"
    exit 0
fi
start_comp
"$bin/nexus-tray-watcher" >"$out/watcher.log" 2>&1 &
sleep 1
start_shell
move 640 400
export WAYLAND_DISPLAY="$sock" XDG_CURRENT_DESKTOP=NexusOS LIBGL_ALWAYS_SOFTWARE=1
cat >"$out/sample.py" <<'P'
import gi
gi.require_version("Gtk", "3.0")
gi.require_version("AyatanaAppIndicator3", "0.1")
from gi.repository import AyatanaAppIndicator3 as A, Gtk
i = A.Indicator.new("sample", "foot", A.IndicatorCategory.APPLICATION_STATUS)
i.set_status(A.IndicatorStatus.ACTIVE)
i.set_title("Sample")
m = Gtk.Menu()
for w in (Gtk.MenuItem(label="Open"), Gtk.CheckMenuItem(label="Sounds", active=True), Gtk.SeparatorMenuItem(), Gtk.MenuItem(label="Quit")):
    if w.get_label() == "Quit":
        w.connect("activate", lambda *_: (print("quit", flush=True), Gtk.main_quit()))
    m.append(w)
m.show_all()
i.set_menu(m)
Gtk.main()
P
python3 "$out/sample.py" >"$out/sample.log" 2>&1 &
useradd -m person 2>/dev/null || true
# VLC refuses to run as root unless told otherwise in its own binary.
sed 's/geteuid/getppid/' /usr/bin/vlc >"$out/vlc" && chmod +x "$out/vlc"
"$out/vlc" --no-qt-privacy-ask >"$out/vlc.log" 2>&1 &
nextcloud >"$out/nextcloud.log" 2>&1 &
sleep 12
keys() {
    gdbus call --session -d org.kde.StatusNotifierWatcher -o /StatusNotifierWatcher \
        -m org.freedesktop.DBus.Properties.Get org.kde.StatusNotifierWatcher RegisteredStatusNotifierItems
}
keys
shot start
n=$(keys | grep -o "'[^']*'" | wc -l)
for ((i = 0; i < n; i++)); do
    key super+b
    for ((j = 0; j < i; j++)); do key Right; done
    key Menu
    sleep 1.5
    shot "real-$i"
    key Escape
    sleep 0.3
done
sed -n '/\[tray\]/,$p' "$XDG_CONFIG_HOME/nexus/settings.toml"
pass "$n programs"
