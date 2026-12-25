# A program built like LocalSend's archive (no menu entry, the logo deep in
# its assets, a window id of its own) is installed through the window: name,
# icon, task bar and top bar. One installed without an icon is repaired and
# gets its letter. Only in a container.
# accounts
# shellcheck shell=bash
[[ -f /.dockerenv ]] || { echo "SKIP [apps-icons]: only in a container"; exit 0; }
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_APPS_DEBUG=$XDG_RUNTIME_DIR/apps.sock XDG_DATA_HOME=$HOME/data
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"

# bubblewrap cannot make namespaces here: a stand-in that only translates the
# bound paths, in this throwaway container.
if ! bwrap --unshare-all --ro-bind / / true 2>/dev/null; then
    cp /usr/bin/bwrap "$XDG_RUNTIME_DIR/bwrap.real"
    trap 'cp "$XDG_RUNTIME_DIR/bwrap.real" /usr/bin/bwrap; kill $(jobs -p) 2>/dev/null || true' EXIT
    cat >/usr/bin/bwrap <<'PY'
#!/usr/bin/python3
import os, sys
a, i, at = sys.argv[1:], 0, {}
takes = {"--setenv": 2, "--ro-bind": 2, "--bind": 2, "--ro-bind-try": 2, "--symlink": 2,
         "--proc": 1, "--dev": 1, "--tmpfs": 1, "--chdir": 1}
while i < len(a) and a[i].startswith("--"):
    n = takes.get(a[i], 0)
    if a[i] in ("--ro-bind", "--bind") and a[i + 2].startswith("/run/"):
        at[a[i + 2]] = a[i + 1]
    i += n + 1
words = [at.get(w, w) for w in a[i:]]
os.execv(words[0], words)
PY
    chmod 755 /usr/bin/bwrap
fi

made=$XDG_RUNTIME_DIR/made/LocalSend
img=$made/data/flutter_assets/assets/img
mkdir -p "$img" "$made/lib"
# The program is a terminal that calls its window what the real one does.
cp /usr/bin/foot "$made/localsend_app"
printf '\x7fELF' >"$made/lib/libapp.so"
convert -size 512x512 xc:none -fill '#128c7e' -draw 'circle 256,256 256,20' \
    -fill white -draw 'circle 256,256 256,170' "PNG32:$img/logo-512.png"
convert "$img/logo-512.png" -resize 32x32 "PNG32:$img/logo-32.png"
tar -C "$XDG_RUNTIME_DIR/made" -czf "$HOME/LocalSend-1.17.0-linux-x86-64.tar.gz" LocalSend

# As 0.1.1 left one without an icon.
old=$XDG_DATA_HOME/nexus-apps/notepad
mkdir -p "$old/files" "$XDG_DATA_HOME/applications"
cp /usr/bin/foot "$old/files/notepad"
printf '{"id":"notepad","name":"Notepad","version":"2.0","appimage":false,"program":"notepad","icon":null,"kb":900,"installed":1766000000}' \
    >"$old/app.json"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_APPS_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin); a=s["windows"][-1]["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
is() { expect "$1" "$2" st "$3"; }
shot() { sleep 0.8; import -window root "$out/$1.png"; }
appid() { msg windows | python3 -c 'import json,sys
print(" ".join(w["app_id"] for w in json.load(sys.stdin)["windows"]))'; }
theme() {
    printf '[appearance]\ndark = %s\n' "$1" >"$XDG_CONFIG_HOME/nexus/settings.toml"
    sleep 1.5
}

start_comp a
"$bin/nexus-apps" --repair
tile=$XDG_DATA_HOME/nexus-apps/notepad/files/.nexus-icon.svg
grep -q '<svg' "$tile" || fail "the old install got no letter"
grep -q "^Icon=$tile\$" "$XDG_DATA_HOME/applications/nexus-app-notepad.desktop" || fail "its menu entry has no icon"
pass "an app installed before is repaired"

env WAYLAND_DISPLAY="$sock" "$bin/nexus-apps" "$HOME/LocalSend-1.17.0-linux-x86-64.tar.gz" >>"$out/apps.log" 2>&1 &
for _ in $(seq 100); do [[ $(st 'a["sheet"]["app"]' 2>/dev/null) == LocalSend ]] && break; sleep 0.1; done
is "the archive is looked at" LocalSend 'a["sheet"]["app"]'
shot sheet-dark
xdotool key Return
is "installed" true '"LocalSend" in a["rows"]'
entry=$XDG_DATA_HOME/applications/nexus-app-localsend.desktop
icon=$XDG_DATA_HOME/nexus-apps/localsend/files/.nexus-icon.png
grep -q "^Icon=$icon\$" "$entry" || fail "no icon in the menu entry: $(cat "$entry")"
cmp -s "$icon" "$img/logo-512.png" || fail "not the large logo"
shot list-dark
theme false
shot list-light
xdotool key ctrl+w
pass "a LocalSend-like archive: name and logo"

# Both programs run; their windows call themselves something else.
start_shell
run=$XDG_DATA_HOME/nexus-apps
env WAYLAND_DISPLAY="$sock" "$run/notepad/files/notepad" --app-id=some.other.Name >"$out/notepad.log" 2>&1 &
expect "the old one's window is its own" nexus-app-notepad appid
env WAYLAND_DISPLAY="$sock" "$run/localsend/files/LocalSend/localsend_app" \
    --app-id=org.localsend.localsend_app >"$out/localsend.log" 2>&1 &
expect "the window is the installed program's" "nexus-app-notepad nexus-app-localsend" appid
shot running-light
theme true
shot running-dark
pass "its windows are joined to its entry"
