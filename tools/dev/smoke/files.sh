# The file manager, with real clicks, keys and drags, on real files, checked
# through its debug socket and on the disk.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_FILES_DEBUG=$XDG_RUNTIME_DIR/files.sock XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
files=$bin/nexus-files
t=$HOME/t
mkdir -p "$t/Invoices" "$t/Photos" "$HOME/Documents" "$HOME/Downloads" "$HOME/Pictures"
printf 'Quarter one\nTotal 1200\n' >"$t/report.txt"
printf 'a,b\n1,2\n' >"$t/sales.csv"
printf 'secret\n' >"$t/.hidden"
printf 'x%.0s' $(seq 5000) >"$t/notes.md"
convert -size 320x200 gradient:red-blue "$t/sunset.png"
convert -size 200x300 gradient:green-yellow "$t/Photos/leaf.jpg"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_FILES_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin)
w=next((x for x in s["windows"] if x["focused"]), s["windows"][-1]); a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
winrect() {
    msg windows | python3 -c 'import json,sys
ws=json.load(sys.stdin)["windows"]; w=next((w for w in ws if w["focused"]), ws[-1]); r=w["rect"]; print(r["x"],r["y"],r["w"],r["h"])'
}
nwin() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }
at() { local x y _w _h; read -r x y _w _h < <(winrect); move $((x + $1)) $((y + $2)); xdotool click "${3:-1}"; sleep 0.3; }
run() { xdotool type --delay 15 -- "$1"; sleep 0.3; }
is() { expect "$1" "$2" st "$3"; }
there() { for _ in $(seq 50); do [[ -e $1 ]] && return 0; sleep 0.1; done; fail "$2: $1 is not there"; }
away() { for _ in $(seq 50); do [[ ! -e $1 ]] && return 0; sleep 0.1; done; fail "$2: $1 is still there"; }
# spot NAME [list]: window coordinates of a thing in the view or the side bar.
spot() {
    st "next(f'{int(p[1])} {int(p[2])}' for p in a['${2:-points}'] if p[0]=='$1')"
}
on() { local x y; read -r x y < <(spot "$1" "${3:-points}"); at "$x" "$y" "${2:-1}"; }
twice() { local x y wx wy _w _h; read -r x y < <(spot "$1"); read -r wx wy _w _h < <(winrect); move $((wx + x)) $((wy + y)); xdotool click --repeat 2 --delay 80 1; sleep 0.5; }
# pull FROM TO [list]: drag a thing onto another.
pull() {
    local x y u v wx wy _w _h
    read -r x y < <(spot "$1")
    read -r u v < <(spot "$2" "${3:-points}")
    read -r wx wy _w _h < <(winrect)
    drag $((wx + x)) $((wy + y)) $((wx + u)) $((wy + v)) "${4:-}"
}

start_comp a
app=""
# Stand-ins for the programs that draw PDF pages, film frames and HEIC
# pictures: the test image has none of them. Without bubblewrap in a container,
# the helper is told it is already fenced.
stubs=$HOME/stubs
mkdir -p "$stubs"
convert -size 180x256 xc:white -fill '#b91c1c' -draw 'rectangle 20,30 160,60' "$stubs/page.png"
printf '#!/bin/sh\nfor last; do :; done\ncp "%s/page.png" "$last.png"\n' "$stubs" >"$stubs/pdftoppm"
printf '#!/bin/sh\ncp "%s/page.png" "$4"\n' "$stubs" >"$stubs/ffmpegthumbnailer"
printf '#!/bin/sh\ncp "%s/page.png" "$2"\n' "$stubs" >"$stubs/heif-dec"
chmod +x "$stubs"/{pdftoppm,ffmpegthumbnailer,heif-dec}
export PATH=$stubs:$PATH NEXUS_FENCED=1
python3 "$root/tools/dev/smoke/files-kinds.py" "$HOME/types" "$HOME/looks" \
    "$(find "$root/assets/fonts" -name '*.ttf' | head -n 1)"

start() {
    env WAYLAND_DISPLAY="$sock" "$files" "$@" >>"$out/files.log" 2>&1 &
    app=$!
    for _ in $(seq 100); do dbg state >/dev/null 2>&1 && [[ $(nwin) -ge 1 ]] && break; sleep 0.05; done
    sleep 0.8
}
start "$t"
expect "app id" org.nexusos.Files field 1 app_id
read -r _ _ w h < <(winrect)
[[ "$w $h" == "960 620" ]] || fail "first size $w x $h"
echo "   first frame after $(dbg stats | python3 -c 'import json,sys;s=json.load(sys.stdin);print(s["first_draw_ms"],"ms, PSS",s["pss_kb"]//1024,"MB")')"
is "folders first" "['Invoices', 'Photos', 'notes.md', 'report.txt', 'sales.csv', 'sunset.png']" 'a["names"]'
sleep 1.5; shot icons-dark

# Selecting.
on report.txt; is "click selects" "['report.txt']" 'a["selected"]'
key shift+Right; is "shift extends" 2 'a["n_selected"]'
key ctrl+a; is "all" 6 'a["n_selected"]'
key Escape; is "none" 0 'a["n_selected"]'
read -r wx wy ww wh < <(winrect)
read -r vx vy vw vh < <(st '" ".join(str(int(v)) for v in a["view"])')
drag $((wx + vx + vw - 30)) $((wy + vy + vh - 30)) $((wx + vx + 20)) $((wy + vy + 20)) rubber-band
is "rubber band" 6 'a["n_selected"]'
key Escape; run 'sal'; is "type to jump" "['sales.csv']" 'a["selected"]'

# Going places.
sleep 1; twice Photos; is "into" "$t/Photos" 'a["place"]'
is "inside" "['leaf.jpg']" 'a["names"]'
key alt+Left; is "back" "$t" 'a["place"]'
key alt+Right; is "forward" "$t/Photos" 'a["place"]'
key alt+Up; is "up" "$t" 'a["place"]'
key ctrl+l; run "$t/Invoices"; key Return; is "typed path" "$t/Invoices" 'a["place"]'
is "empty folder" 0 'a["count"]'
key BackSpace; is "backspace goes back" "$t" 'a["place"]'
on Trash 1 side; is "trash from the side" trash 'a["place"]'
key alt+Left

# Making and naming.
key ctrl+shift+n; is "asks a name" input 'a["sheet"]["kind"]'
run 'Letters'; key Return; there "$t/Letters" "new folder"
is "it is selected" "['Letters']" 'a["selected"]'
key F2; is "rename in place" Letters 'a["renaming"]'
shot rename
run 'Mail'; key Return; there "$t/Mail" "renamed"; away "$t/Letters" "renamed"
key ctrl+z; there "$t/Letters" "undo rename"
key ctrl+y; there "$t/Mail" "redo rename"
sleep 0.5; on report.txt; key F2; run 'summary'; key Return; there "$t/summary.txt" "the ending stays"
key ctrl+z; there "$t/report.txt" "back"

# Copy, cut, paste, and the clipboard other programs see.
sleep 0.5; on report.txt; key ctrl+c
expect "uri list" "file://$t/report.txt" sh -c "WAYLAND_DISPLAY=$sock wl-paste -n -t text/uri-list | tr -d '\r\n'"
expect "gnome files" "copy file://$t/report.txt" sh -c "WAYLAND_DISPLAY=$sock wl-paste -n -t x-special/gnome-copied-files | tr '\n' ' ' | sed 's/ $//'"
twice Invoices; key ctrl+v; there "$t/Invoices/report.txt" "paste"
cmp -s "$t/report.txt" "$t/Invoices/report.txt" || fail "copy differs"
# Again: the clash is asked, and nothing is lost by Enter.
printf 'changed here\n' >"$t/Invoices/report.txt"
key ctrl+v; is "clash" clash 'a["sheet"]["kind"]'
shot clash
key Return; there "$t/Invoices/report (2).txt" "keep both"
[[ $(cat "$t/Invoices/report.txt") == "changed here" ]] || fail "clash overwrote"
# From another program.
printf 'from outside\n' >"$HOME/outside.txt"
WAYLAND_DISPLAY="$sock" wl-copy -t text/uri-list "file://$HOME/outside.txt" >/dev/null 2>&1
sleep 0.3; key ctrl+v; there "$t/Invoices/outside.txt" "paste from another program"
key alt+Left
sleep 0.5; on sales.csv; key ctrl+x; twice Mail; key ctrl+v
there "$t/Mail/sales.csv" "cut and paste"; away "$t/sales.csv" "cut and paste"
key ctrl+z; there "$t/sales.csv" "undo move"; key alt+Left

# Trash, undo, and for ever.
sleep 0.5; on notes.md; key Delete; away "$t/notes.md" "to the trash"
there "$XDG_DATA_HOME/Trash/files/notes.md" "in the trash"
key ctrl+z; there "$t/notes.md" "undo trash"
sleep 0.5; on notes.md; key shift+Delete; is "asks first" buttons 'a["sheet"]["kind"]'
shot delete-asks
key Return; is "Enter keeps it" "" 'a["sheet"]'; there "$t/notes.md" "not deleted"
key shift+Delete; key Right Return; away "$t/notes.md" "deleted"

# Drag and drop: onto a folder moves, Ctrl copies, onto the trash trashes.
sleep 0.5; pull report.txt Mail points dragging
there "$t/Mail/report.txt" "drag moves"; away "$t/report.txt" "drag moves"
sleep 0.5; xdotool keydown ctrl; pull sales.csv Mail; xdotool keyup ctrl
there "$t/Mail/sales.csv" "ctrl drag copies"; there "$t/sales.csv" "ctrl drag keeps"
sleep 0.5; pull sales.csv Trash side; away "$t/sales.csv" "drag to the trash"
key ctrl+z; there "$t/sales.csv" "undo"

# Views, hidden files, sorting.
key ctrl+h; is "hidden shown" true '".hidden" in a["names"]'
key ctrl+h; is "hidden again" false '".hidden" in a["names"]'
key ctrl+5; is "details" Details 'a["mode"]'; sleep 0.5; shot details-dark
key ctrl+6; is "tiles" Tiles 'a["mode"]'; sleep 0.3; shot tiles-dark
key ctrl+2

# The view for folders without their own, and for every folder.
view_row() { # words of a row of the View menu, opened with its button
    key Escape; at 852 92; is "view menu" menu 'w["overlay"]'
    local n i
    n=$(st "next(i for i,r in enumerate(w['rows']) if '$1' in r)")
    key Home
    for ((i = 0; i < n; i++)); do key Down; done
    key Return; sleep 0.3
}
go() { key ctrl+l; run "$1"; key Return; is "in $1" false 'a["loading"]'; sleep 0.3; }
key ctrl+4; go "$t/Photos"; is "other folders keep theirs" "Large icons" 'a["mode"]'
go "$t"; is "this one kept its own" List 'a["mode"]'
view_row "Make this"; go "$t/Photos"; is "default view" List 'a["mode"]'
key ctrl+2; go "$t"; key ctrl+1; view_row "every folder"
go "$t/Photos"; is "in every folder" "Large icons" 'a["mode"]'
go "$t"; key ctrl+2

# Search.
key ctrl+f; run 'leaf'; is "finds below" "['leaf.jpg']" 'a["names"]'
shot search
key Escape; is "search ends" "$t" 'a["place"]'

# Preview, properties, details pane, menus.
sleep 0.5; on sunset.png; key space; is "preview" picture 'a["sheet"]["content"]'
shot preview
key space; is "closed" "" 'a["sheet"]'
key alt+Return; is "properties" properties 'a["sheet"]["kind"]'
is "a picture says how large it is" "['Dimensions', '320 x 200']" 'a["sheet"]["look"]'
sleep 0.5; shot properties
key Escape
on sunset.png; key alt+Return; is "its name is in the panel" sunset.png 'a["sheet"]["name"]'
is "what opens it is named" true 'a["sheet"]["opens"] is not None'
sleep 0.5; shot properties-text
key Escape
at 1 1 >/dev/null 2>&1 || true
on sunset.png 3; is "menu" menu 'w["overlay"]'; shot menu
key Escape
on sunset.png 3; is "a picture can be the wallpaper" true '"Set as wallpaper" in w["rows"]'
for _ in $(seq "$(st 'w["rows"].index("Set as wallpaper") + 1')"); do key Down; done; key Return
sleep 0.5
grep -q 'sunset.png' "$XDG_CONFIG_HOME/nexus/settings.toml" || fail "the wallpaper was not saved"
pass "set as wallpaper"

# Tabs.
key ctrl+t; is "two tabs" 2 'len(a["tabs"])'
key ctrl+Tab; is "other tab" 0 'a["active"]'
key ctrl+Tab; key ctrl+w; is "one tab" 1 'len(a["tabs"])'
key ctrl+shift+t; is "reopened" 2 'len(a["tabs"])'
shot tabs
key ctrl+w

# Compress and extract from the menu, restore from the trash.
downs() { for _ in $(seq "$1"); do key Down; done; key Return; }
sleep 0.5; on sales.csv 3; downs 11; is "asks the archive's name" Compress 'a["sheet"]["title"]'
key Return; there "$t/sales.zip" "compressed"
is "the archive is selected" "['sales.zip']" 'a["selected"]'
sleep 0.5; on sales.zip 3; downs 11; there "$t/sales (2).csv" "extracted beside, nothing replaced"
cmp -s "$t/sales.csv" "$t/sales (2).csv" || fail "extracted copy differs"
rm "$t/sales.zip" "$t/sales (2).csv"
if command -v gio >/dev/null; then
    # What another program threw away is in our trash.
    echo gone >"$t/by-gio.txt"; gio trash "$t/by-gio.txt"
    sleep 0.3; on Trash 1 side; is "gio's file is listed" true '"by-gio.txt" in a["names"]'
    sleep 0.5; on by-gio.txt 3; downs 1; there "$t/by-gio.txt" "restored"
    key alt+Left; rm "$t/by-gio.txt"
fi

# Another program asks to show a file in its folder.
env WAYLAND_DISPLAY="$sock" "$files" --dbus-service >>"$out/files.log" 2>&1 &
service=$!
for _ in $(seq 50); do
    dbus-send --session --print-reply --dest=org.freedesktop.DBus /org/freedesktop/DBus \
        org.freedesktop.DBus.NameHasOwner string:org.freedesktop.FileManager1 2>/dev/null | grep -q true && break
    sleep 0.1
done
WAYLAND_DISPLAY="$sock" dbus-send --session --type=method_call --dest=org.freedesktop.FileManager1 \
    /org/freedesktop/FileManager1 org.freedesktop.FileManager1.ShowItems \
    "array:string:file://$t/Photos/leaf.jpg" string:
kill -0 $service || fail "the service left"
expect "a window for it" 2 nwin
sleep 0.8; is "its folder" "$t/Photos" 'a["place"]'; is "the file is selected" "['leaf.jpg']" 'a["selected"]'
key ctrl+w; expect "closed again" 1 nwin
kill $service

# The list follows changes made by others.
echo hi >"$t/appeared.txt"; is "watched" true '"appeared.txt" in a["names"]'
rm "$t/appeared.txt"; is "watched gone" false '"appeared.txt" in a["names"]'

# One process for every window.
env WAYLAND_DISPLAY="$sock" "$files" "$t/Photos" >>"$out/files.log" 2>&1 || fail "second start"
expect "second window" 2 nwin
# Other scenarios run Files too: count only those with our folder.
ours=0
for pid in $(pgrep -x nexus-files); do
    ! grep -qzx "XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR" "/proc/$pid/environ" 2>/dev/null || ours=$((ours + 1))
done
[[ $ours == 1 ]] || fail "$ours processes"
sleep 0.5; key ctrl+w; expect "Ctrl+W" 1 nwin

# Narrow, light.
read -r x y w h < <(winrect)
drag $((x + w - 3)) $((y + h - 3)) $((x + 437)) $((y + h - 3))
sleep 0.6; shot narrow
key ctrl+q
for _ in $(seq 50); do kill -0 $app 2>/dev/null || break; sleep 0.1; done
! kill -0 $app 2>/dev/null || fail "Ctrl+Q did not end it"
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
rm -f "$XDG_DATA_HOME/nexus/files.json"
start "$t"
sleep 1.5; on sunset.png; shot icons-light
key ctrl+5; sleep 0.5; shot details-light

# Every kind of file has its picture, and what can have a preview gets one.
show() { key ctrl+l; run "$1"; key Return; is "in $1" false 'a["loading"]'; sleep 0.3; }
looks_all="book.epub camera.cr2 drawing.svg film.mp4 letters.ttf notes.txt paper.pdf photo.heic picture.png really-a-jpeg.txt scan.tiff script.py song.mp3"
previews() { # label
    for _ in $(seq 150); do
        [[ $(st 'len(a["pictured"])') == 13 ]] && break
        sleep 0.1
    done
    is "$1" "$looks_all" '" ".join(sorted(a["pictured"]))'
}
# Larger window: nothing is asked for that is not on screen.
key super+Up; sleep 0.6
show "$HOME/looks"; key ctrl+1; previews "previews in the grid"; sleep 0.3; shot looks-light
key ctrl+5; sleep 0.5; previews "previews in details"; shot looks-details-light
key ctrl+2
for thing in notes.txt:text paper.pdf:picture song.mp3:picture letters.ttf:picture drawing.svg:picture book.epub:picture camera.cr2:picture script.py:text; do
    key Escape; run "${thing%:*}"
    sleep 0.3; key space
    for _ in $(seq 50); do [[ $(st 'a["sheet"]["content"]') != loading ]] && break; sleep 0.1; done
    is "Space on ${thing%:*}" "${thing#*:}" 'a["sheet"]["content"]'
    case ${thing%:*} in notes.txt | letters.ttf) shot "space-${thing%.*}" ;; esac
    key space; sleep 1
done
show "$HOME/types"; key ctrl+2; sleep 0.5; shot types-medium-light
key ctrl+3; sleep 0.5; shot types-small-light
key ctrl+5; sleep 0.5; shot types-details-light
key ctrl+2
# The same in the dark theme, which is followed without a restart.
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"; sleep 1
sleep 0.5; shot types-dark
show "$HOME/looks"; key ctrl+1; previews "previews in the dark"; sleep 0.3; shot looks-dark
key ctrl+2
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"; sleep 1
show "$t"
key super+Down; sleep 0.6

# Idle means no frames.
sleep 2.5
draws() { dbg stats | python3 -c 'import json,sys; print(json.load(sys.stdin)["draws"])'; }
d0=$(draws); sleep 3; d1=$(draws)
echo "   idle 3 s: $((d1 - d0)) app frames; PSS $(pss $app) MB"
((d1 - d0 <= 1)) || fail "draws while idle"

# A folder of 100,000 files.
mkdir "$t/big" && (cd "$t/big" && seq -f 'file%06g.txt' 100000 | xargs touch)
start_ms=$(date +%s%3N)
key ctrl+l; run "$t/big"; key Return
for _ in $(seq 100); do [[ $(st 'a["loading"]') == false && $(st 'a["count"]') == 100000 ]] && break; sleep 0.1; done
is "all of them" 100000 'a["count"]'
echo "   100,000 files listed within $(($(date +%s%3N) - start_ms)) ms of typing; PSS $(pss $app) MB"
key End; is "jump to the end" "['file100000.txt']" 'a["selected"]'
# Rows cut by the lower edge leave nothing on the line below them. The window
# is made a little taller each time, so that the edge cuts a row elsewhere.
key ctrl+5; key Home; sleep 0.5
for n in 1 2 3 4; do
    read -r wx wy ww wh < <(winrect)
    move $((wx + ww * 3 / 4)) $((wy + wh * 3 / 4))
    xdotool keydown super mousedown 3; sleep 0.2
    move $((wx + ww * 3 / 4)) $((wy + wh * 3 / 4 + 7)); sleep 0.2
    xdotool mouseup 3 keyup super; sleep 0.5
    read -r wx wy _ wh < <(winrect)
    read -r vx vy vw vh < <(st '" ".join(str(int(v)) for v in a["view"])')
    below="$((vw / 2))x$((wh - vy - vh - 3))+$((wx + vx + 30))+$((wy + vy + vh + 1))"
    key Home; move $((wx + vx + 200)) $((wy + vy + 100)); sleep 0.4; shot "scroll-$n-a"
    xdotool click 5; sleep 0.4; shot "scroll-$n-b"
    (($(differ_in "$below" "scroll-$n-a" "scroll-$n-b") == 0)) || fail "rows are drawn below the list"
done
# A name that begins no file here is looked for, with what was typed kept.
sleep 1; run 'zebra'; is "typing searches" zebra 'a["search"]'
shot big
kill $app
! grep -q panicked "$out/files.log" || fail "a panic was logged"
stop_comp
pass "files"
