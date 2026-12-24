# Music, with real keys and clicks, checked through its debug socket. The songs
# are made here and the sound goes to a sink that only keeps time.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_MUSIC_DEBUG=$XDG_RUNTIME_DIR/music.sock XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache
export NEXUS_MUSIC_SINK="fakesink sync=true"
mkdir -p "$XDG_CONFIG_HOME/nexus"
theme() { printf '[appearance]\ndark = %s\n' "$1" >"$XDG_CONFIG_HOME/nexus/settings.toml"; }
theme true
music=$bin/nexus-music
m=$HOME/Music

wav() { # file seconds
    python3 -c 'import sys,wave
w=wave.open(sys.argv[1],"wb"); w.setnchannels(2); w.setsampwidth(2); w.setframerate(22050)
w.writeframes(b"\0"*int(22050*4*float(sys.argv[2])))' "$1" "$2"
}
song() { # folder file seconds title artist album genre number
    mkdir -p "$m/$1"
    wav "$HOME/s.wav" "$3"
    oggenc -Q -q 0 -t "$4" -a "$5" -l "$6" -G "$7" -N "$8" -o "$m/$1/$2.ogg" "$HOME/s.wav"
}
song Tide 1 40 "Low tide" "Harbour Lights" "Low tide" Folk 1
song Tide 2 40 "Breakwater" "Harbour Lights" "Low tide" Folk 2
song Tide 3 40 "Gulls at six in the morning over the long grey harbour wall" "Harbour Lights" "Low tide" Folk 3
song Lanterns 1 3 "Paper one" "Mira Vance" "Paper lanterns" Pop 1
song Lanterns 2 3 "Paper two" "Mira Vance" "Paper lanterns" Pop 2
song Lanterns 3 40 "Paper three" "Mira Vance" "Paper lanterns" Pop 3
song Tamil 1 40 "மழை நேரத்து பாடல்" "தமிழ்க் குழு" "மழை" Folk 1
wav "$m/loose.wav" 40
convert -size 500x500 xc:'#2f6f7e' -fill '#f4c430' -draw 'circle 320,180 320,260' "$m/Tide/cover.jpg"
convert -size 500x500 xc:'#8e3f45' -fill '#f4b59a' -draw 'rectangle 90,260 410,420' "$m/Lanterns/cover.jpg"
printf '[00:00.00]The water goes out\n[00:05.00]and leaves the stones\n[00:30.00]and comes again\n' >"$m/Tide/1.lrc"
mkdir "$m/Playlists"
printf '#EXTM3U\n../Tide/2.ogg\n../Lanterns/3.ogg\n' >"$m/Playlists/Evening.m3u8"
printf 'not music' >"$m/broken.mp3"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_MUSIC_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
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
is() { expect "$1" "$2" st "$3"; }
winrect() {
    msg windows | python3 -c 'import json,sys
w=json.load(sys.stdin)["windows"][-1]; r=w["rect"]; print(r["x"],r["y"],r["w"],r["h"])'
}
at() { local x y _w _h; read -r x y _w _h < <(winrect); click $((x + $1)) $((y + $2)); }
launch() {
    env WAYLAND_DISPLAY="$sock" "$music" "$@" >>"$out/music.log" 2>&1 &
    app=$!
    for _ in $(seq 60); do dbg state >/dev/null 2>&1 && break; sleep 0.1; done
}
quit() {
    key ctrl+q
    for _ in $(seq 50); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
    ! kill -0 "$app" 2>/dev/null || fail "Ctrl+Q did not end it"
    rm -f "$NEXUS_MUSIC_DEBUG"
}
# The sidebar, from the top: Recently added, Songs, Albums, ...
place() { at 100 $((106 + 36 * $1)); }
mpris() {
    dbus-send --session --print-reply --dest=org.mpris.MediaPlayer2.NexusMusic /org/mpris/MediaPlayer2 "$@"
}

start_comp a
launch
is "library read" 9 'a["track_count"]'
is "albums" 4 'a["albums_count"]'
is "the playlist" "['Evening']" 'a["playlists"]'
is "nothing plays yet" false 'a["playing"]'
sleep 1
shot songs
place 0; is "recent" "Recently added" 'a["section"]'; sleep 0.3; shot recent
place 2; is "albums page" Albums 'a["section"]'; sleep 1; shot albums
place 3; is "artists" Artists 'a["section"]'; shot artists
place 4; is "genres" Genres 'a["section"]'; shot genres
place 5; is "folders" Folders 'a["section"]'; shot folders
place 6; is "favourites" Favourites 'a["section"]'; shot favourites-empty
at 100 398; is "playlist page" Evening 'a["section"]'; is "its songs" 2 'a["shown_count"]'; sleep 0.5; shot playlist
# Search answers while typing.
key ctrl+f; text_in "harbour wall"; is "search" 1 'a["shown_count"]'; shot search
key ctrl+a BackSpace; text_in "zzz"; is "no result" 0 'a["shown_count"]'; shot search-none
key ctrl+a BackSpace; key Escape
place 2
key Down Return; is "an album opened" true 'a["detail"]'; is "three songs" 3 'a["shown_count"]'; sleep 0.8; shot album
# Play it: Down takes the first row, Return plays from there.
key Down Return
is "playing" true 'a["playing"]'
is "the first song" "Low tide" 'a["title"]'
is "queued" 3 'a["queue_len"]'
is "cover" true 'a["has_cover"]'
is "words" 3 'a["lyrics_lines"]'
sleep 2
is "time passes" true 'a["position_ms"] >= 1000'
key space; is "paused" false 'a["playing"]'
key space; is "again" true 'a["playing"]'
key n; is "next" Breakwater 'a["title"]'
key p; is "back" "Low tide" 'a["title"]'
key s; is "shuffle" true 'a["shuffle"]'; key s; is "shuffle off" false 'a["shuffle"]'
key r; is "repeat all" All 'a["repeat"]'; key r; is "repeat one" One 'a["repeat"]'; key r; is "repeat off" Off 'a["repeat"]'
key f; is "favourite" 1 'a["favourites_count"]'
key Right; is "seek forward" true 'a["position_ms"] >= 5000'
shot playing
# The queue: a drag moves a row.
key q; is "queue panel" Queue 'a["side"]'; sleep 0.5; shot queue
read -r x y w _h < <(winrect)
drag $((x + w - 200)) $((y + 40 + 49 + 20)) $((x + w - 200)) $((y + 40 + 49 + 100))
is "dragged to the end" 2 'a["queue_at"]'
key e; is "sound panel" Sound 'a["side"]'; sleep 0.5; shot sound
read -r x y w _h < <(winrect)
click $((x + w - 180)) $((y + 40 + 106))
is "a preset" true 'a["eq"] != [0.0] * 10'
key Escape; is "panel closed" "" 'a["side"]'
key ctrl+2; is "now playing" NowPlaying 'a["screen"]'; sleep 1; shot now
key ctrl+m; is "small window" true 'a["mini"]'
is "really small" 400 'int(w["width"])'; is "one window" 1 'len(s["windows"])'; sleep 1; shot mini
key ctrl+m; is "full again" false 'a["mini"]'; is "full size" 1000 'int(w["width"])'
is "where it was" NowPlaying 'a["screen"]'; sleep 0.5
key ctrl+1
# Media keys reach it over MPRIS.
mpris org.mpris.MediaPlayer2.Player.PlayPause >/dev/null
is "paused from outside" false 'a["playing"]'
expect "says so" 1 sh -c "dbus-send --session --print-reply --dest=org.mpris.MediaPlayer2.NexusMusic /org/mpris/MediaPlayer2 org.freedesktop.DBus.Properties.Get string:org.mpris.MediaPlayer2.Player string:PlaybackStatus | grep -c Paused"
# Paused and still: nothing is drawn.
sleep 3
a=$(stats draws); sleep 2; b=$(stats draws)
((b - a <= 1)) || fail "idle: $((b - a - 1)) frames in 2 s"
echo "   idle: 0 frames in 2 s; first frame $(stats first_draw_ms) ms"
# A new file shows by itself.
cp "$m/loose.wav" "$m/later.wav"
is "a new song" 10 'a["track_count"]'
# A playlist made from the keyboard.
key ctrl+n; is "name asked" true 'a["sheet"]'; shot sheet
text_in "Morning"; key Return
is "made" "['Evening', 'Morning']" 'a["playlists"]'
[[ -f $m/Playlists/Morning.m3u8 ]] || fail "no playlist file"
# Songs follow each other by themselves.
key ctrl+f; text_in "paper"
is "three found" 3 'a["shown_count"]'
read -r x y w _h < <(winrect)
at 300 $((40 + 64 + 25 + 20))
is "from the first" "Paper one" 'a["title"]'
expect "the second follows" "Paper two" st 'a["title"]'
expect "then the third" "Paper three" st 'a["title"]'
# Closing while playing keeps the music.
read -r x y w _h < <(winrect)
click $((x + w - 20)) $((y + 20))
expect "no window" 0 sh -c "$bin/nexus-msg windows | python3 -c 'import json,sys;print(len(json.load(sys.stdin)[\"windows\"]))'"
kill -0 "$app" || fail "closing ended the music"
ticks() { awk '{print $14 + $15}' "/proc/$app/stat"; }
sleep 1; a=$(ticks); sleep 10; b=$(ticks)
cpu=$(awk -v t=$((b - a)) -v hz="$(getconf CLK_TCK)" 'BEGIN { printf "%.1f", t / hz * 10 }')
echo "   hidden and playing: $cpu % of a core, PSS $(pss "$app") MB"
# A second start brings the window back and ends at once.
env WAYLAND_DISPLAY="$sock" "$music" >>"$out/music.log" 2>&1
is "window again, still playing" true 'a["playing"]'
quit
[[ -s $XDG_DATA_HOME/nexus/music.json ]] || fail "nothing was remembered"
# It goes on where it stopped, paused.
launch
is "the song is back" "Paper three" 'a["title"]'
is "paused" false 'a["playing"]'
quit
# Opening a file plays it with its folder.
launch "$m/Tide/2.ogg"
is "opened" Breakwater 'a["title"]'
is "with the folder" 3 'a["queue_len"]'
quit

theme false
launch
is "light" 10 'a["track_count"]'
sleep 1; shot light-songs
place 2; sleep 1; shot light-albums
key Down Return; sleep 0.5; shot light-album
key space; key ctrl+2; sleep 1; shot light-now
key q; sleep 0.5; shot light-queue
key e; sleep 0.5; shot light-sound
quit
# A small window, both themes.
printf '{"width":640,"height":480}' >"$XDG_DATA_HOME/nexus/music-window.json"
launch
is "small" 640 'int(w["width"])'
sleep 1; shot small-songs
key ctrl+2; sleep 1; shot small-now
quit
theme true
printf '{"width":640,"height":480}' >"$XDG_DATA_HOME/nexus/music-window.json"
launch
sleep 1; shot small-songs-dark
key q; sleep 0.5; shot small-queue
quit
# An empty library says what to do.
rm -rf "$m" "$XDG_CACHE_HOME" "$XDG_DATA_HOME"
mkdir "$m"
launch
is "empty" 0 'a["track_count"]'
sleep 1; shot empty
quit
! grep -q panicked "$out/music.log" || fail "a panic was logged"
stop_comp
pass "library, search, albums, playing, gapless, queue drag, equalizer, words, small window, MPRIS, hidden, resume, open, light"
