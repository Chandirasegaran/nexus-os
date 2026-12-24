# Photos, with real clicks and keys, checked through its debug socket.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_PHOTOS_DEBUG=$XDG_RUNTIME_DIR/photos.sock XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
photos=$bin/nexus-photos
pics=$HOME/Pictures
python3 "$root/tools/dev/smoke/photos.py" "$pics"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_PHOTOS_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin)
w=s["windows"][-1]; a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
stats() { dbg stats | python3 -c 'import json,sys;print(json.load(sys.stdin)[sys.argv[1]])' "$1"; }
winrect() {
    msg windows | python3 -c 'import json,sys
w=json.load(sys.stdin)["windows"][-1]; r=w["rect"]; print(r["x"],r["y"],r["w"],r["h"])'
}
# at X Y [button]: a point of the window; vat DX DY: from the middle of the view.
at() { local x y _w _h; read -r x y _w _h < <(winrect); move $((x + $1)) $((y + $2)); xdotool click "${3:-1}"; sleep 0.3; }
middle() { local x y w h; read -r x y w h < <(winrect); echo "$((x + w / 2)) $((y + 40 + (h - 88) / 2))"; }
mid_colour() { # shot dx dy
    local x y
    read -r x y < <(middle)
    shot "$1"
    colour "$1" $((x + $2)) $((y + $3))
}
is() { expect "$1" "$2" st "$3"; }
launch() {
    env WAYLAND_DISPLAY="$sock" "$photos" "$@" >>"$out/photos.log" 2>&1 &
    app=$!
    for _ in $(seq 60); do dbg state >/dev/null 2>&1 && break; sleep 0.1; done
}
near_colour() { # what have want
    python3 -c 'import sys
a,b=sys.argv[1],sys.argv[2]
sys.exit(0 if all(abs(int(a[i:i+2],16)-int(b[i:i+2],16))<12 for i in (0,2,4)) else 1)' "$2" "$3" || fail "$1: colour $2, wanted $3"
}

start_comp a
launch "$pics/a1.png"
is "opens the file" a1.png 'a["shown"]'
is "all of the folder" 8 'a["count"]'
is "not blown up" 100 'a["zoom"]'
expect "app id" org.nexusos.Photos field 1 app_id
sleep 0.5
near_colour "picture on screen" "$(mid_colour open 0 0)" C02020
# The next one is turned as the camera says.
key Right; is "next" a2.jpg 'a["shown"]'
is "EXIF turn" "[100, 200]" 'a["full"]'
is "camera" "Nexus One" 'a["camera"]'
is "date" "2025:03:14 09:26:53" 'a["taken"]'
sleep 0.4
near_colour "turned: top" "$(mid_colour exif 0 -50)" 2040C0
near_colour "turned: bottom" "$(mid_colour exif 0 50)" 20A040
key i; is "information" true 'a["info"]'; sleep 0.3; shot info; key i
key Right; is "gif" a3.gif 'a["shown"]'; is "frames" 2 'a["frames"]'
a=$(stats draws); sleep 1; b=$(stats draws); ((b - a >= 2)) || fail "the GIF does not move ($a $b)"
key Right; is "svg" a4.svg 'a["shown"]'
key Right; is "bmp" a5.bmp 'a["shown"]'
key Right; is "tiff" a6.tiff 'a["shown"]'; is "tiff read" "[300, 200]" 'a["full"]'
key Right; is "webp" a7.webp 'a["shown"]'
key Right; is "broken" z-broken.jpg 'a["shown"]'
is "says why" "This file is broken or is not a picture." 'a["error"]'
shot broken
key Right; is "round to the first" a1.png 'a["shown"]'
key Left; is "and back" z-broken.jpg 'a["shown"]'
key Home; is "home" a1.png 'a["shown"]'
# Zoom: keys, Ctrl+wheel to the pointer, drag, fit.
key plus; key plus; is "zoom in" 156 'a["zoom"]'
key minus; is "zoom out" 125 'a["zoom"]'
key 0; is "fit" true 'a["fit"]'
read -r mx my < <(middle)
move $((mx + 100)) $my
xdotool keydown ctrl
for _ in $(seq 8); do xdotool click 4; sleep 0.05; done
xdotool keyup ctrl
sleep 0.5
is "Ctrl+wheel zooms" true 'a["zoom"] > 300 and a["at"] == 0'
# The point under the pointer stayed: the picture's middle went left.
is "to the pointer" true 'a["place"][0] + a["place"][2] / 2 < -50'
is "sharp pixels are not needed past the file's own" false 'a["tile"]'
before=$(st 'a["place"][0]')
drag $mx $my $((mx + 60)) $my
is "drag moves" true "a['place'][0] > $before + 20"
shot zoomed
key 0; key 1; is "full size" 100 'a["zoom"]'
# Wheel steps.
# (The nested test screen sends each notch twice.)
xdotool click 5; is "wheel: forward" true '0 < a["at"] < 4'
xdotool click 4; is "wheel: back" a1.png 'a["shown"]'
# Nothing moves, nothing is drawn.
sleep 3.5
a=$(stats draws); sleep 2; b=$(stats draws)
# Asking is itself one frame.
((b - a <= 1)) || fail "idle: $((b - a - 1)) frames in 2 s"
echo "   idle: 0 frames in 2 s"
# Delete and undo.
key Delete
is "trashed" a2.jpg 'a["shown"]'
[[ ! -e $pics/a1.png && -e $XDG_DATA_HOME/Trash/files/a1.png ]] || fail "not in the trash"
is "undo offered" true 'a["undo"]'
shot deleted
key ctrl+z
is "back again" a1.png 'a["shown"]'
[[ -e $pics/a1.png ]] || fail "undo did not restore"
key F11; is "full screen" true 'a["full_screen"]'; sleep 0.8; shot fullscreen; key F11; is "windowed" false 'a["full_screen"]'
key F5; is "slide show" true 'a["slideshow"]'; expect "it steps by itself" a2.jpg st 'a["shown"]'
key Escape; is "stopped" false 'a["slideshow"]'
# A second start hands its file to this window; a huge one is refused.
env WAYLAND_DISPLAY="$sock" "$photos" "$HOME/huge.png" >>"$out/photos.log" 2>&1
is "handed over" huge.png 'a["shown"]'
is "too large" "This picture is too large to open." 'a["error"]'
env WAYLAND_DISPLAY="$sock" "$photos" "$pics/a5.bmp" >>"$out/photos.log" 2>&1
is "and the next" a5.bmp 'a["shown"]'
key ctrl+c; is "copied" Copied 'w["toast"]'
expect "clipboard has the pixels" 1 sh -c "WAYLAND_DISPLAY=$sock wl-paste --list-types | grep -c '^image/png$'"
read -r mx my < <(middle)
move $mx $my; xdotool click 3; sleep 0.4; is "right click menu" menu 'w["overlay"]'
key Down Down Down Return
expect "wallpaper set" 1 sh -c "grep -c 'wallpaper-[0-9]*\.jpg' '$XDG_CONFIG_HOME/nexus/settings.toml'"
kill "$app"; wait "$app" 2>/dev/null || true

# Edit: crop and turn, saved as a copy; then Save, which keeps the original.
rm -f "$NEXUS_PHOTOS_DEBUG"
convert -size 200x100 xc:'#c02020' -size 200x100 xc:'#2040c0' +append "$HOME/two.png"
cp "$HOME/two.png" "$HOME/two.orig"
launch --standalone "$HOME/two.png"
is "to edit" two.png 'a["shown"]'
key e; is "edit" Edit 'a["screen"]'
sleep 0.4
# Drag the left edge of the crop frame to the middle of the picture.
read -r x y w h < <(winrect)
cx=$((x + (w - 260) / 2)); cy=$((y + 40 + (h - 40) / 2))
drag $((cx - (w - 292) / 2)) $cy $cx $cy
is "crop frame" true '0.45 < a["edit"]["crop"][0] < 0.55'
shot edit
key Return; is "saved" View 'a["screen"]'
is "the copy is shown" 'two (edited).png' 'a["shown"]'
size=$(identify -format '%wx%h' "$HOME/two (edited).png")
case $size in 1[89]?x100 | 20?x100) ;; *) fail "crop size $size" ;; esac
expect "only the right half" 2040C0FF convert "$HOME/two (edited).png" -format '%[hex:p{20,50}]' info:
cmp -s "$HOME/two.png" "$HOME/two.orig" || fail "a copy changed the original"
# Save: turned, in the original's place.
key End; is "the original" two.png 'a["shown"]'
key e; is "edit again" Edit 'a["screen"]'
key r; is "turned" "[100, 400]" 'a["edit"]["size"]'
read -r x y w h < <(winrect)
at $((w - 130)) $((h - 14 - 36 - 6 - 18))
is "saved in place" View 'a["screen"]'
expect "turned on disk" 100x400 identify -format '%wx%h' "$HOME/two.png"
cmp -s "$XDG_DATA_HOME/Trash/files/two.png" "$HOME/two.orig" || fail "the original is not in the trash"
# A page for the printer.
kill "$app"; wait "$app" 2>/dev/null || true; rm -f "$NEXUS_PHOTOS_DEBUG"
export NEXUS_PHOTOS_PRINT_TO=$XDG_RUNTIME_DIR/page.pdf
launch --standalone "$HOME/two.png"
is "again" two.png 'a["shown"]'
key ctrl+p; expect "page made" yes sh -c "head -c4 '$XDG_RUNTIME_DIR/page.pdf' | grep -q PDF && echo yes"
unset NEXUS_PHOTOS_PRINT_TO
kill "$app"; wait "$app" 2>/dev/null || true

# The library: everything in Pictures by month, newest first.
rm -f "$NEXUS_PHOTOS_DEBUG"
touch -d '2026-05-02 10:00' "$pics"/*
touch -d '2026-12-20 10:00' "$pics/a1.png"
launch --standalone
is "library" Library 'a["screen"]'
is "eight pictures" 8 'a["grid_count"]'
is "months" "['December 2026', 'May 2026', 'March 2025']" 'a["months"]'
sleep 1.5
shot library
key ctrl+f; text_in "march 2025"; is "search by date" "['a2.jpg']" 'a["grid"]'
key ctrl+a BackSpace; text_in "a6"; is "search by name" "['a6.tiff']" 'a["grid"]'
key ctrl+a BackSpace; is "all again" 8 'a["grid_count"]'
at 84 200; is "a click opens" View 'a["screen"]'; is "the newest" a1.png 'a["shown"]'
key f; is "favourite" true 'a["favourite"]'
key Escape; is "back to the grid" Library 'a["screen"]'
key ctrl+2; is "favourites" "['a1.png']" 'a["grid"]'
key ctrl+1; key Right Left; key space; is "tile menu" menu 'w["overlay"]'
key Down Return; is "album picker" menu 'w["overlay"]'
key Down Return; is "name asked" true 'a["sheet"]'
text_in "Holiday"; key Return; is "album made" "['Holiday:1']" 'a["albums"]'
is "still in the grid" Library 'a["screen"]'
key ctrl+3; sleep 0.5; shot albums
[[ -s $XDG_DATA_HOME/nexus-photos/library.json ]] || fail "nothing was saved"
kill "$app"; wait "$app" 2>/dev/null || true; rm -f "$NEXUS_PHOTOS_DEBUG"

# Ten thousand pictures.
mkdir "$pics/many"
convert -size 200x150 xc:'#507090' "$pics/many/p1.png"
for i in $(seq 2 10000); do ln "$pics/many/p1.png" "$pics/many/p$i.png"; done
begin=$(date +%s%3N)
launch --standalone
is "ten thousand" 10008 'a["grid_count"]'
echo "   10,000 pictures listed $(($(date +%s%3N) - begin)) ms after start, PSS $(($(stats pss_kb) / 1024)) MB"
read -r mx my < <(middle)
move $mx $my
begin=$(date +%s%3N)
xdotool click --repeat 40 --delay 5 5
st 'a["screen"]' >/dev/null
echo "   40 wheel notches, then an answer, in $(($(date +%s%3N) - begin)) ms"
key End; is "end of the grid" Library 'a["screen"]'; sleep 1; shot library-end
kill "$app"; wait "$app" 2>/dev/null || true; rm -f "$NEXUS_PHOTOS_DEBUG"
rm -rf "$pics/many"

# A large picture: time to see it, and memory.
convert -size 4000x3000 plasma:fractal -quality 90 "$HOME/big12.jpg"
convert -size 8660x5774 gradient:red-blue -quality 85 "$HOME/big50.jpg"
rm -f "$NEXUS_PHOTOS_DEBUG"
for i in 1 2; do # the second is the warm start
    launch --standalone "$HOME/big12.jpg"
    is "12 MP" big12.jpg 'a["shown"]'
    sleep 1
    echo "   12 MP, start $i: first frame $(stats first_draw_ms) ms, picture $(st 'a["ready_ms"]') ms, PSS $(($(stats pss_kb) / 1024)) MB"
    ((i == 2)) || { kill "$app"; wait "$app" 2>/dev/null || true; rm -f "$NEXUS_PHOTOS_DEBUG"; }
done
shot big12
key 1; is "full size asks for sharp pixels" true 'a["tile"]'
echo "   12 MP at 100 %: PSS $(pss "$app") MB (from /proc)"
shot big12-full
kill "$app"; wait "$app" 2>/dev/null || true; rm -f "$NEXUS_PHOTOS_DEBUG"
launch --standalone "$HOME/big50.jpg"
is "50 MP" big50.jpg 'a["shown"]'
is "scaled for the screen" true 'a["size"][0] <= 1280 and a["full"] == [8660, 5774]'
sleep 0.5
echo "   50 MP: picture $(st 'a["ready_ms"]') ms, PSS $(($(stats pss_kb) / 1024)) MB"
kill "$app"; wait "$app" 2>/dev/null || true
# The light theme.
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
rm -f "$NEXUS_PHOTOS_DEBUG"
launch --standalone
is "light: library" 8 'a["grid_count"]'
sleep 1.5; shot light-library
at 84 200; is "light: a picture" View 'a["screen"]'; key i; sleep 0.5; shot light-view
key e; is "light: edit" Edit 'a["screen"]'; sleep 0.4; shot light-edit
kill "$app"; wait "$app" 2>/dev/null || true
stop_comp
pass "open, step, turn, zoom, delete and undo, broken file, idle, library, edit and save, copy, wallpaper, print page, light"
