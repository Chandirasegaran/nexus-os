#!/usr/bin/env bash
# FileChooser portal end-to-end checks through xdg-desktop-portal and D-Bus.
# shellcheck shell=bash
source "$(dirname "$0")/lib.sh"

xdp=/usr/libexec/xdg-desktop-portal
if [[ ! -x $xdp ]]; then
    pass "skipped: no xdg-desktop-portal here"
    exit 0
fi

export XDG_DATA_HOME="$HOME/data" XDG_CACHE_HOME="$HOME/cache"
export NEXUS_PORTAL_FILES_DEBUG="$XDG_RUNTIME_DIR/picker-debug.sock"
mkdir -p "$XDG_RUNTIME_DIR/portals" "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME/nexus"
data="$root/crates/nexus-portal/data"
cp "$data/nexus.portal" "$data/nexusos-portals.conf" "$XDG_RUNTIME_DIR/portals/"
export XDG_CURRENT_DESKTOP=NexusOS XDG_DESKTOP_PORTAL_DIR="$XDG_RUNTIME_DIR/portals"

printf '[appearance]\ndark = true\naccent = "#F4C430"\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"

t="$HOME/docs"
mkdir -p "$t/Projects" "$HOME/Documents" "$HOME/Downloads"
printf 'hello\n' >"$t/notes.txt"
printf 'tamil\n' >"$t/தமிழ்.txt"
printf 'secret\n' >"$t/.secret.txt"
python3 -c 'import sys; open(sys.argv[1], "wb").write(b"raw")' "$t/$(printf 'bad\xffname.txt')"
convert -size 128x128 gradient:red-blue "$t/photo.png"

start_comp a
env WAYLAND_DISPLAY="$sock" "$bin/nexus-portal" >"$out/portal.log" 2>&1 &
portal_pid=$!
env WAYLAND_DISPLAY="$sock" "$xdp" -v >"$out/xdp.log" 2>&1 &
sleep 1.5

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_PORTAL_FILES_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
nwin() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }
wait_picker() {
    for _ in $(seq 100); do dbg state >/dev/null 2>&1 && [[ $(nwin) -ge 1 ]] && return 0; sleep 0.1; done
    fail "picker window did not open"
}
wait_closed() {
    for _ in $(seq 100); do [[ $(nwin) == 0 ]] && return 0; sleep 0.1; done
    fail "picker window did not close"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin)
a=s["windows"][-1]["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
is() { expect "$1" "$2" st "$3"; }
ask() {
    local name="$1" json="$2"
    env WAYLAND_DISPLAY="$sock" python3 "$root/tools/dev/smoke/picker_client.py" "$json" >"$out/$name.json" 2>&1 &
    client_pid=$!
    wait_picker
    sleep 0.6
}
result_ok() {
    python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert d["code"]==0, d' "$out/$1.json" \
        || fail "$1 failed: $(cat "$out/$1.json")"
}

# 1. Direct backend calls without xdg-desktop-portal are refused.
gdbus call --session -d org.freedesktop.impl.portal.desktop.nexus \
    -o /org/freedesktop/portal/desktop -m org.freedesktop.impl.portal.FileChooser.OpenFile \
    /org/freedesktop/portal/desktop/request/1_1/f "" "" "Open" "{}" >"$out/direct.log" 2>&1 || true
grep -q '^(uint32 2,' "$out/direct.log" || fail "direct call was not refused: $(cat "$out/direct.log")"
pass "direct FileChooser calls are refused"

# 2. Settings portal exposes icon-theme and accent-color for GTK / Firefox.
gdbus call --session -d org.freedesktop.portal.Desktop -o /org/freedesktop/portal/desktop \
    -m org.freedesktop.portal.Settings.ReadOne org.gnome.desktop.interface icon-theme >"$out/icon.log"
grep -q "Adwaita" "$out/icon.log" || fail "missing icon-theme: $(cat "$out/icon.log")"
pass "settings portal exposes icon-theme"

# 3. OpenFile: dark mode, filters, choices, Ctrl+H, grid view, typing jump, non-UTF-8 URI.
req1=$(python3 - <<PY
import json
print(json.dumps({
    "method": "OpenFile",
    "title": "Open document\u202e",
    "accept_label": "Open",
    "multiple": True,
    "current_folder": "$t",
    "filters": [
        ["Text files", [[0, "*.txt"]]],
        ["Pictures", [[1, "image/*"]]],
    ],
    "choices": [
        ["ro", "Read only", [], "false"],
        ["enc", "Encoding", [["utf8", "UTF-8"], ["latin1", "Latin-1"]], "utf8"],
    ],
}))
PY
)
ask open1 "$req1"
is "loaded folder" "$t" 'a["dir"]'
is "hidden off by default" false "'.secret.txt' in a['names']"
sleep 0.5
shot open-dark
echo "   first frame after $(dbg stats | python3 -c 'import json,sys;s=json.load(sys.stdin);print(s["first_draw_ms"],"ms, PSS",s["pss_kb"]//1024,"MB")')"

key ctrl+h
is "hidden shown" true "'.secret.txt' in a['names']"
key ctrl+h

for _ in $(seq 20); do
    [[ $(st 'a["focus"]') == "Some(Filter)" ]] && break
    key Tab
done
key Return
sleep 0.3
shot type-menu-open
key Escape
for _ in $(seq 20); do
    [[ $(st 'a["focus"]') == "Some(List)" ]] && break
    key shift+Tab
done

# Grid view with thumbnails, and back.
key ctrl+1
is "grid view" Grid 'a["view_mode"]'
sleep 0.8
shot grid-dark
key ctrl+2
is "list view" List 'a["view_mode"]'

# Type to jump to non-UTF-8 file and confirm.
xdotool type --delay 40 "bad"
sleep 0.3
key Return
wait "$client_pid"
wait_closed
result_ok open1
python3 - <<PY
import json
d = json.load(open("$out/open1.json"))
assert d["results"]["uris"] == ["file://$t/bad%FFname.txt"], d
assert dict(d["results"]["choices"]) == {"ro": "false", "enc": "utf8"}, d
PY
pass "OpenFile dark, grid, Ctrl+H, jump, choices and non-UTF-8 percent-encoded URI"

# 4. Last folder kept per program (no current_folder passed).
req2=$(python3 -c 'import json; print(json.dumps({"method":"OpenFile","title":"Again"}))')
ask open2 "$req2"
is "reopens last folder" "$t" 'a["dir"]'
# No filter this time, so the picture is listed: the grid shows its preview.
key ctrl+1
sleep 0.8
is "previews in the chooser" true '"photo.png" in a["pictured"]'
shot chooser-previews
key ctrl+2
key Escape
wait "$client_pid" || true
wait_closed
python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert d["code"]==1, d' "$out/open2.json"
pass "last folder kept per program and Escape cancels"

# 5. Directory mode + New folder (Ctrl+Shift+N).
req3=$(python3 - <<PY
import json
print(json.dumps({"method": "OpenFile", "title": "Pick folder", "directory": True, "current_folder": "$t"}))
PY
)
ask folder1 "$req3"
key ctrl+shift+n
sleep 0.3
xdotool type --delay 30 "Exported"
sleep 0.2
key Return
is "new folder created" true "'Exported' in a['names']"
key Return
is "entered new folder" "$t/Exported" 'a["dir"]'
key Return
wait "$client_pid"
wait_closed
result_ok folder1
python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert d["results"]["uris"] == ["file://"+sys.argv[2]], d' \
    "$out/folder1.json" "$t/Exported"
pass "directory mode and new folder creation"

# 6. SaveFile with overwrite confirmation + light mode screenshot.
printf '[appearance]\ndark = false\naccent = "#2A6FDB"\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 0.4
req4=$(python3 - <<PY
import json
print(json.dumps({
    "method": "SaveFile",
    "title": "Save document",
    "current_folder": "$t",
    "current_name": "notes.txt",
}))
PY
)
ask save1 "$req4"
sleep 0.4
shot open-light
key Return
sleep 0.4
shot save-overwrite
# The keyboard starts on Cancel: Enter again replaces nothing.
key Return
sleep 0.3
is "still open" "$t" 'a["dir"]'
key Return
sleep 0.4
key Tab
key Return
wait "$client_pid"
wait_closed
result_ok save1
python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert d["results"]["uris"] == ["file://"+sys.argv[2]], d' \
    "$out/save1.json" "$t/notes.txt"
pass "SaveFile overwrite prompt and light mode"

# A name with a slash is refused, and Tab reaches Cancel.
ask slash '{"method":"SaveFile","title":"Slash","current_name":"x"}'
key ctrl+a
xdotool type --delay 30 "/tmp/out"
key Return
sleep 0.3
is "still asking" /tmp/out 'a["save_name"]'
for _ in $(seq 20); do
    key Tab
    [[ $(st 'a["focus"]') == "Some(Cancel)" ]] && break
done
is "Tab reaches Cancel" "Some(Cancel)" 'a["focus"]'
shot focus-cancel
key Return
wait "$client_pid" || true
wait_closed
python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); assert d["code"]==1, d' "$out/slash.json"
pass "a slash in the name is refused; the keyboard reaches Cancel"

# Save as a type: the ending follows, and the question names the real file.
printf 'old\n' >"$t/shot.jpg"
req=$(python3 - <<PY
import json
print(json.dumps({"method": "SaveFile", "title": "Save picture", "current_folder": "$t",
    "current_name": "shot.png", "filters": [["PNG image", [[0, "*.png"]]],
    ["JPG image", [[0, "*.jpg"]]], ["All files", [[0, "*"]]]]}))
PY
)
ask typed "$req"
for _ in $(seq 20); do
    [[ $(st 'a["focus"]') == "Some(Filter)" ]] && break
    key Tab
done
key Return
sleep 0.3
shot type-menu-save
key Down
key Return
sleep 0.3
is "ending follows the type" shot.jpg 'a["save_name"]'
for _ in $(seq 20); do
    [[ $(st 'a["focus"]') == "Some(Accept)" ]] && break
    key Tab
done
key Return
sleep 0.4
shot type-overwrite
key Tab
key Return
wait "$client_pid"
wait_closed
result_ok typed
python3 - <<PY
import json
d = json.load(open("$out/typed.json"))
assert d["results"]["uris"] == ["file://$t/shot.jpg"], d
assert d["results"]["current_filter"][0] == "JPG image", d
PY
pass "saving as a type changes the ending and returns the type"

# 7. SaveFiles + 640x480 layout screenshot.
printf '{"width":640,"height":480}' >"$XDG_DATA_HOME/nexus/portal-files-window.json"
req5=$(python3 - <<PY
import json
print(json.dumps({
    "method": "SaveFiles",
    "title": "Save files",
    "current_folder": "$t/Projects",
    "files": ["alpha.txt", "beta.txt"],
}))
PY
)
ask save_many "$req5"
read -r _ _ sw sh < <(msg windows | python3 -c 'import json,sys; r=json.load(sys.stdin)["windows"][-1]["rect"]; print(r["x"],r["y"],r["w"],r["h"])')
[[ "$sw $sh" == "640 480" ]] || fail "expected 640x480, got ${sw}x${sh}"
shot open-640x480
key Return
wait "$client_pid"
wait_closed
result_ok save_many
python3 - <<PY
import json
d = json.load(open("$out/save_many.json"))
assert d["results"]["uris"] == ["file://$t/Projects/alpha.txt", "file://$t/Projects/beta.txt"], d
PY
pass "SaveFiles and 640x480 layout"
ask small '{"method":"SaveFile","title":"Save small","current_name":"a.png","filters":[["PNG image",[[0,"*.png"]]]],"choices":[["ro","Read only",[],"false"]]}'
sleep 0.4
shot type-640x480
key Escape
wait "$client_pid" || true
wait_closed

# 8. The real Firefox opens and saves through this picker.
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
cat >"$t/page.html" <<'NX_HTML_END'
<!doctype html><title>pick a file</title>
<body style="margin:0"><button style="width:100vw;height:80vh"
 onclick="f.click()">Pick</button><input id="f" type="file" hidden
 onchange="document.title='got '+this.files[0].name"></body>
NX_HTML_END
mkdir -p "$HOME/ff"
cat >"$HOME/ff/user.js" <<'NX_JS_END'
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("widget.use-xdg-desktop-portal.file-picker", 1);
user_pref("widget.use-xdg-desktop-portal.settings", 1);
NX_JS_END
env WAYLAND_DISPLAY="$sock" MOZ_ENABLE_WAYLAND=1 GTK_USE_PORTAL=1 \
    firefox-esr --no-remote --profile "$HOME/ff" "file://$t/page.html" >"$out/firefox.log" 2>&1 &
ff=$!
titles() { msg windows | python3 -c 'import json,sys; print(" | ".join(w.get("title","") for w in json.load(sys.stdin)["windows"]))'; }
for _ in $(seq 600); do [[ $(titles) == *"pick a file"* ]] && break; sleep 0.1; done
sleep 3
read -r fx fy fw fh < <(msg windows | python3 -c 'import json,sys; r=json.load(sys.stdin)["windows"][0]["rect"]; print(r["x"],r["y"],r["w"],r["h"])')
move $((fx + fw / 2)) $((fy + fh / 2))
xdotool click 1
wait_picker
sleep 1
shot firefox-open
key ctrl+l
xdotool type --delay 20 "$t"
key Return
is "typed path" "$t" 'a["dir"]'
xdotool type --delay 40 "notes"
key Return
for _ in $(seq 100); do [[ $(titles) == *"got notes.txt"* ]] && break; sleep 0.1; done
[[ $(titles) == *"got notes.txt"* ]] || fail "firefox did not get the file: $(titles)"
pass "Firefox opens a file through the picker"
sleep 0.5
key ctrl+s
wait_picker
sleep 1
shot firefox-save
key ctrl+l
xdotool type --delay 20 "$t/Projects"
key Return
is "typed path" "$t/Projects" 'a["dir"]'
for _ in $(seq 20); do
    [[ $(st 'a["focus"]') == "Some(Accept)" ]] && break
    key Tab
done
saved=$(st 'a["save_name"]')
key Return
for _ in $(seq 100); do [[ -s "$t/Projects/$saved" ]] && break; sleep 0.1; done
[[ -s "$t/Projects/$saved" ]] || fail "firefox did not save $saved: $(ls "$t/Projects")"
pass "Firefox saves a file through the picker"
kill "$ff" 2>/dev/null || true

kill -0 "$portal_pid" || fail "nexus-portal died"
stop_comp
