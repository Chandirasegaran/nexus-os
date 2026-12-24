#!/usr/bin/env bash
# Dark mode reaches other toolkits: a GTK program, asked through GTK itself.
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import ctypes; ctypes.CDLL("libgtk-3.so.0")' 2>/dev/null; then
    echo "SKIP [$name]: no GTK 3 in this image"
    exit 0
fi
if ! GSETTINGS_BACKEND=memory gsettings get org.gnome.desktop.interface color-scheme >/dev/null 2>&1; then
    echo "SKIP [$name]: no desktop settings schemas in this image"
    exit 0
fi
source "$(dirname "$0")/settings.bash"
export GSETTINGS_BACKEND=dconf
# The bus would start the settings service with the folders it was born with.
dbus-update-activation-environment HOME XDG_CONFIG_HOME XDG_RUNTIME_DIR
cat >"$out/ask.py" <<'PY'
import ctypes, sys
gtk, gobject = ctypes.CDLL("libgtk-3.so.0"), ctypes.CDLL("libgobject-2.0.so.0")
gtk.gtk_init(None, None)
gtk.gtk_settings_get_default.restype = ctypes.c_void_p
settings = ctypes.c_void_p(gtk.gtk_settings_get_default())
dark, font = ctypes.c_int(), ctypes.c_char_p()
gobject.g_object_get(settings, b"gtk-application-prefer-dark-theme", ctypes.byref(dark), None)
gobject.g_object_get(settings, b"gtk-font-name", ctypes.byref(font), None)
print(dark.value if sys.argv[1] == "dark" else font.value.decode())
PY
gtk() { env WAYLAND_DISPLAY="$sock" GDK_BACKEND=wayland python3 -I "$out/ask.py" "$1"; }
scheme() { gsettings get org.gnome.desktop.interface color-scheme; }
printf '[appearance]\ndark = true\n' >"$conf"
start_comp a
start_shell
expect "GTK is dark" 1 gtk dark
expect "and says so to portals" "'prefer-dark'" scheme
start --page personalize --row theme
key Right
kept "Light" false appearance dark
expect "GTK follows to light" 0 gtk dark
expect "and the scheme" "'default'" scheme
echo "   GTK's font: $(gtk font)"
pass "GTK 3 follows dark and light"
! grep -q panicked "$out/shell.log" || fail "a panic was logged"
quit
stop_comp
