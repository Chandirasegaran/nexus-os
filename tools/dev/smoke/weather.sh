# The weather service and app against a local stand-in for Open-Meteo.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_WEATHER_DEBUG=$XDG_RUNTIME_DIR/weather.sock XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache
export NEXUS_WEATHER_SERVICE=$bin/nexus-weather-service
server=$root/tools/dev/smoke/weather-server.py
python3 "$server" "$XDG_RUNTIME_DIR/port" >"$out/server.log" 2>&1 &
for _ in $(seq 50); do [[ -s $XDG_RUNTIME_DIR/port ]] && break; sleep 0.1; done
export NEXUS_WEATHER_URL="http://127.0.0.1:$(cat "$XDG_RUNTIME_DIR/port")"
conf=$XDG_CONFIG_HOME/nexus/settings.toml
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME/nexus"
look() { # dark reduce places(yes/no)
    { printf '[appearance]\ndark = %s\nreduce_motion = %s\n' "$1" "$2"
      [[ $3 == no ]] || python3 "$server" settings; } >"$conf.new"
    mv "$conf.new" "$conf"
    sleep 1.2
}

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_WEATHER_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
w=json.load(sys.stdin)["windows"][-1]; a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
stats() { dbg stats | python3 -c 'import json,sys;print(json.load(sys.stdin)[sys.argv[1]])' "$1"; }
is() { expect "$1" "$2" st "$3"; }
launch() {
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-weather" >>"$out/weather.log" 2>&1 &
    app=$!
    for _ in $(seq 60); do dbg state >/dev/null 2>&1 && break; sleep 0.1; done
}
quit() { kill "$app" 2>/dev/null || true; wait "$app" 2>/dev/null || true; rm -f "$NEXUS_WEATHER_DEBUG"; }
# Processor time the app used in SECONDS, in milliseconds.
ticks() { awk '{print $14 + $15}' "/proc/$app/stat"; }
cpu_in() { local a b; a=$(ticks); sleep "$1"; b=$(ticks); echo $(((b - a) * 1000 / $(getconf CLK_TCK))); }
drawn_in() { local a b; a=$(stats draws); sleep "$1"; b=$(stats draws); echo $((b - a)); }

printf '[appearance]\ndark = true\n' >"$conf"
start_comp a
launch
is "asks for a place first" true 'a["adding"]'
sleep 0.5; shot empty
[[ ! -s $out/server.log ]] || fail "asked before a place was chosen"
text_in "Testville"; key Return
is "places found" 3 'len(a["found"])'
shot find
key Return
is "picked" 1 'len(a["places"])'
is "weather came" "24°" 'a["temperature"]'
is "ten days" 10 'a["days"]'
sleep 0.8; shot one

# Six places, one sky each.
look true false yes
is "six places" 6 'len(a["places"])'
is "all fetched" 10 'a["days"]'
sleep 3
kinds=(day night rain snow storm fog)
pictures=(clear clear rain snow storm fog)
for i in 0 1 2 3 4 5; do
    ((i == 0)) || key Down
    is "${kinds[$i]} chosen" "$i" 'a["selected"]'
    is "${kinds[$i]} picture" "${pictures[$i]}" 'a["picture"]'
    sleep 0.8; shot "dark-${kinds[$i]}"
done
key Down; is "round to the first" 0 'a["selected"]'

# Hours, measures, menus.
for _ in $(seq 8); do key Right; done
is "a later hour" 8 'a["hour"]'
sleep 0.6; shot hour
key Escape; is "back to now" "" 'a["hour"]'
key 2; is "rain chart" 1 'a["metric"]'; sleep 0.4; shot chart-rain
key 3; sleep 0.4; shot chart-wind; key 1
key ctrl+u; is "units menu" menu 'w["overlay"]'; shot units
key Down; key Return; is "fahrenheit" true 'a["fahrenheit"]'; is "in fahrenheit" "75°" 'a["temperature"]'
key ctrl+u; key Up; key Return; is "celsius again" false 'a["fahrenheit"]'
key ctrl+e; is "place menu" menu 'w["overlay"]'; key Escape
key Delete; is "asks before removing" dialog 'w["overlay"]'; shot remove; key Escape
key ctrl+f; is "add again" true 'a["adding"]'; shot add; key Escape; is "cancelled" false 'a["adding"]'

# It moves, cheaply, and stops when it cannot be seen. Processor time of the
# app in ten seconds, and pictures drawn in two, for three skies.
for i in 0 1 2; do
    echo "cpu ms in 10 s, sky $i: $(cpu_in 10), frames $(drawn_in 2) in 2 s" | tee -a "$out/cpu.out"
    key Down
done
key Down # the third sky again: rain or snow
for _ in 1 2 3 4; do key Up; done
sleep 1
n=$(drawn_in 2)
# 20 a second are drawn. Asking for the count takes time too, so that one or two
# more than 40 fall between the two answers.
((n <= 42)) || fail "frames in two seconds while shown: $n"
pass "frames in 2 s: $n"
for _ in $(seq 2); do key Down; done; sleep 1
n=$(drawn_in 2)
# On a busy PC it rests, and looks again every five seconds.
for _ in $(seq 8); do ((n >= 4)) && break; sleep 4; n=$(drawn_in 2); done
((n >= 4 && n <= 42)) || fail "rain does not move, or too fast: $n"
pass "rain: frames in 2 s: $n"
echo "first frame $(stats first_draw_ms) ms, $(stats pss_kb) kB" | tee "$out/numbers.out"
msg minimize 1; sleep 1.5
n=$(drawn_in 2)
((n <= 2)) || fail "frames while minimised: $n"
msg restore 1; sleep 1
n=$(drawn_in 2)
((n >= 4)) || fail "no movement after restore: $n"
for _ in $(seq 2); do key Up; done

# Light.
look false false yes
sleep 0.5; shot light-day
key Down; key Down; sleep 0.8; shot light-rain
key Down; key Down; key Down; sleep 0.8; shot light-fog
key Down

# Reduce motion: a still picture.
look true true yes
sleep 1
n=$(drawn_in 3)
((n <= 1)) || fail "frames with reduce motion: $n"
shot still

# A large window, its top and its bottom; then a small one.
quit
printf '{"width":1000,"height":700}' >"$XDG_DATA_HOME/nexus/weather-window.json"
look true false yes
launch
sleep 1.5; shot wide
move 700 500
for _ in $(seq 30); do xdotool click 5; sleep 0.03; done
sleep 0.8; shot wide-bottom
quit
printf '{"width":640,"height":480}' >"$XDG_DATA_HOME/nexus/weather-window.json"
look true false yes
launch
is "small" 640 'int(w["width"])'
sleep 1.5; shot small-day
key Down; key Down; sleep 0.8; shot small-rain
quit
# Narrow, with one place only.
printf '{"width":400,"height":640}' >"$XDG_DATA_HOME/nexus/weather-window.json"
launch
sleep 1.5; shot narrow
quit

! grep -q panicked "$out/weather.log" || fail "a panic was logged"
stop_comp
pass "weather"
