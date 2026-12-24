# The app window: pages, keyboard, the store from a list made here, an opened
# file of the wrong kind; dark and light pictures of every page plus 640x480.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_APPS_DEBUG=$XDG_RUNTIME_DIR/apps.sock XDG_DATA_HOME=$HOME/data
export NEXUS_APPS_CATALOG=$XDG_RUNTIME_DIR/catalog
mkdir -p "$XDG_CONFIG_HOME/nexus" "$NEXUS_APPS_CATALOG" "$XDG_DATA_HOME/nexus-apps/demo/files"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
# One app of the user's own, so that the list is never empty.
printf '{"id":"demo","name":"Demo Paint","version":"1.4","appimage":true,"program":"demo","icon":null,"kb":48213,"installed":1766000000}' \
    >"$XDG_DATA_HOME/nexus-apps/demo/app.json"
{
    printf -- '---\nFile: DEP-11\nOrigin: test\n'
    for n in Chess Draw Mail; do
        printf -- '---\nType: desktop-application\nID: %s.desktop\nPackage: nx-%s\nName:\n  C: %s\nSummary:\n  C: A test entry about %s\nCategories:\n- Game\n' \
            "$n" "${n,,}" "$n" "${n,,}"
    done
} >"$NEXUS_APPS_CATALOG/a.yml"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_APPS_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
# st EXPR: a Python expression over the app's state a.
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin); a=s["windows"][-1]["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
winrect() {
    msg windows | python3 -c 'import json,sys
w=json.load(sys.stdin)["windows"][-1]; r=w["rect"]; print(r["x"],r["y"],r["w"],r["h"])'
}
is() { expect "$1" "$2" st "$3"; }
shot() { sleep 0.7; import -window root "$out/$1.png"; }

start_comp a
env WAYLAND_DISPLAY="$sock" "$bin/nexus-apps" >>"$out/apps.log" 2>&1 &
app=$!
for _ in $(seq 100); do [[ $(st 'a["rows"] is not None' 2>/dev/null) == true ]] && break; sleep 0.1; done
is "installed page" Installed 'a["page"]'
is "the own app is listed" true '"Demo Paint" in a["rows"]'
shot installed-dark
xdotool key ctrl+f; xdotool type --delay 20 paint
is "search" 1 'a["visible"]'
xdotool key Escape Delete
shot uninstall-dark
xdotool key Escape ctrl+3
for _ in $(seq 100); do [[ $(st 'a["store"]') == 3 ]] && break; sleep 0.1; done
is "the store reads its list" 3 'a["store"]'
shot store-dark
xdotool key Down
is "arrows move" 1 'a["selected"]'
xdotool key ctrl+2
is "updates page" Updates 'a["page"]'
shot updates-dark
printf 'MZ' >"$HOME/setup.exe"
env WAYLAND_DISPLAY="$sock" "$bin/nexus-apps" "$HOME/setup.exe" >>"$out/apps.log" 2>&1
is "a Windows program is explained" "A Windows program" 'a["sheet"]["title"]'
shot windows-dark
xdotool key Escape
is "escape closes" "" 'a["sheet"]'

# Light theme across every page.
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
for _ in $(seq 50); do dbg state | python3 -c 'import json,sys; sys.exit(0 if json.load(sys.stdin)["dark"] is False else 1)' && break; sleep 0.1; done
xdotool key ctrl+1
shot installed-light
xdotool key ctrl+2
shot updates-light
xdotool key ctrl+3
shot store-light
env WAYLAND_DISPLAY="$sock" "$bin/nexus-apps" "$HOME/setup.exe" >>"$out/apps.log" 2>&1
is "windows sheet light" "A Windows program" 'a["sheet"]["title"]'
shot windows-light
xdotool key Escape

# 640x480 layout check.
xdotool key ctrl+1
read -r x y w h < <(winrect)
drag $((x + w - 3)) $((y + h - 3)) $((x + 640 - 3)) $((y + 480 - 3))
shot installed-640x480

kill -0 "$app" 2>/dev/null || fail "the window ended"
pass "pages, search, store, file sheet, dark/light and 640x480"
