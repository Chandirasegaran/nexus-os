# The Calculator, with real clicks and keys, checked through its debug socket.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_CALCULATOR_DEBUG=$XDG_RUNTIME_DIR/calc.sock XDG_DATA_HOME=$HOME/data
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
calc=$bin/nexus-calc

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_CALCULATOR_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
# st EXPR: a Python expression over the state; w is the focused window, a its app.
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
# at X Y [button]: click a point of the focused window.
at() { local x y _w _h; read -r x y _w _h < <(winrect); move $((x + $1)) $((y + $2)); xdotool click "${3:-1}"; sleep 0.3; }
run() { xdotool type --delay 15 -- "$1"; sleep 0.2; }
is() { expect "$1" "$2" st "$3"; }

start_comp a
start() {
    env WAYLAND_DISPLAY="$sock" "$calc" >>"$out/calc.log" 2>&1 &
    app=$!
    for _ in $(seq 60); do dbg state >/dev/null 2>&1 && [[ $(nwin) -ge 1 ]] && break; sleep 0.1; done
    sleep 0.6
}
start
expect "app id" org.nexusos.Calculator field 1 app_id
read -r _ _ w h < <(winrect)
[[ "$w $h" == "680 600" ]] || fail "first size $w x $h"
echo "   first frame after $(dbg stats | python3 -c 'import json,sys;s=json.load(sys.stdin);print(s["first_draw_ms"],"ms, PSS",s["pss_kb"]//1024,"MB")')"

# Mouse: 7 x 8 =
at 65 363; at 404 363; at 178 363; at 404 558
is "7×8 by mouse" 56 'a["result"]'
is "history" "['7×8=56']" 'a["history"]'
at 291 232; is "C" "" 'a["entry"]'
at 65 493; at 178 558; at 404 232; is "backspace" 1 'a["entry"]'
# Keys.
key Escape; run '0.1+0.2'; is "preview" 0.3 'a["preview"]'; key Return
is "0.1+0.2" 0.3 'a["result"]'
run '*10'; key Return; is "carries on" 3 'a["result"]'
run '12+34'; key Left Left Left; run '9'; is "edit in the middle" '129+34' 'a["entry"]'
key Home Delete End BackSpace; is "home, delete, end" '29+3' 'a["entry"]'
key Escape; run '5/0'; key Return; is "divide by zero" "Can't divide by zero" 'a["error"]'
shot error
key Escape; run '200+10%'; key Return; is "percent" 220 'a["result"]'
# Memory.
key ctrl+p; key Escape; key ctrl+r; is "memory recall" 220 'a["entry"]'
key ctrl+m; is "memory clear" "" 'a["memory"]'
# Paste and copy.
key Escape
WAYLAND_DISPLAY="$sock" wl-copy '1,234.5 * 2' >/dev/null 2>&1
key ctrl+v; is "paste" '1,234.5 * 2' 'a["entry"]'
key Return; key ctrl+c; is "toast" Copied 'w["toast"]'
expect "clipboard" 2469 env WAYLAND_DISPLAY="$sock" wl-paste -n
# Tab goes to a key, Enter presses it.
key Escape; key Tab Tab Tab; key Return; is "Tab and Enter" '%' 'a["entry"]'
is "ring" 2 'a["ring"]'
shot ring
key Escape Escape
# History: click to use, right click for the menu, clear asks first.
at 640 75; is "history click" 2469 'a["entry"]'
at 640 75 3; is "history menu" menu 'w["overlay"]'
shot history-menu
key Down Down Down Down Return; is "pinned" "" 'w["overlay"]'
at 600 540; is "clear asks" dialog 'w["overlay"]'
shot dialog
key Return; is "pinned stays" 1 'len(a["history"])'
key F6; key Delete; is "delete by key" 0 'len(a["history"])'
key Escape
at 646 576; is "history off" true 'a["history_off"]'
key Escape; run '1+1'; key Return; is "nothing kept" 0 'len(a["history"])'
at 646 576; is "history on" false 'a["history_off"]'

# Scientific: by tab click, keys of the pad.
at 153 19; is "scientific" Scientific 'a["mode"]'
key Escape; at 234 191; run '30)'; is "sin 30" 0.5 'a["preview"]'
shot scientific
at 144 191; is "radians" true 'a["radians"]'
at 144 191
key Escape; run '9^9^9^9'; key Return; is "huge power" "Too large" 'a["error"]'
# Programmer.
at 238 19; is "programmer" Programmer 'a["mode"]'
key Escape; run '255'; at 225 169; is "hex" FF 'a["entry"]'
at 429 328; is "bit flip" FE 'a["entry"]'
at 39 140; is "8 bit" 8 'a["bits"]'
at 225 192; is "signed" '−2' 'a["entry"]'
shot programmer
key ctrl+1; is "answer goes along" '−2' 'a["entry"]'
shot standard
# Convert & Currency.
at 320 19; is "convert" Convert 'a["mode"]'
at 57 131; is "temperature" Temperature 'a["category"]'
key Escape; run '100'; is "100 °C" 212 'a["converted"]'
shot convert
at 605 55; is "unit picker" menu 'w["overlay"]'
run 'kel'; is "search narrows" "['Kelvin']" 'w["rows"]'
shot picker
key Return; is "kelvin" K 'a["from"]'
at 606 552; is "swap" '°F' 'a["from"]'
at 60 438; is "currency" Currency 'a["category"]'
is "currency consent" false 'a["currency_enabled"]'
shot currency-empty
mkdir -p "$HOME/.cache/nexus"
printf '{"date":"2026-12-23","rates":[{"code":"EUR","rate":"1"},{"code":"USD","rate":"1.05"},{"code":"INR","rate":"90.30"}]}\n' >"$HOME/.cache/nexus/calculator-rates.json"
at 57 131; at 60 438
key Escape; run '100'; is "100 EUR in USD" 105 'a["converted"]'
is "currency date" "2026-12-23" 'a["currency_date"]'
shot currency
# Date.
at 379 19; is "date" Date 'a["mode"]'
at 331 65; at 206 136; run '15-06-1990'
is "age" true 'a["date"][0].startswith("36 years")'
shot date
# Money (via More menu and shortcuts).
at 430 19; is "more menu" menu 'w["overlay"]'
key Return; is "money" Money 'a["mode"]'
key Tab; run '1000'; is "GST 18%" "1,180" 'a["money_answer"]'
shot money-gst
key Next Next; is "loan" Loan 'a["money_task"]'
key Tab; run '100000'; is "loan answer" true 'a["money_answer"] is not None'
shot money
# Graph.
key ctrl+7; is "graph" Graph 'a["mode"]'
shot graph-empty
key Tab; run 'sin(x)'; is "graph plotted" 1 'a["graph_ok"]'
shot graph
key ctrl+1

# One process for every window.
env WAYLAND_DISPLAY="$sock" "$calc" >>"$out/calc.log" 2>&1 || fail "second start"
expect "second window" 2 nwin
[[ $(pgrep -xc nexus-calc) == 1 ]] || fail "two processes"
sleep 0.5; key ctrl+w; expect "Ctrl+W" 1 nwin
# The title line: its menu, maximize, restore, and drag the corner; the size is kept.
at 480 19 3; is "window menu" "['Minimise', 'Maximise or restore', 'New window', 'Close']" 'w["rows"]'
shot window-menu
key Escape; key F10; is "F10" menu 'w["overlay"]'
key Down Down Down Return; expect "new window from the menu" 2 nwin
sleep 0.5; key ctrl+w; expect "close it" 1 nwin
at 618 19; expect "maximize" maximized field 1 state
read -r _ _ w h < <(winrect); at $((w - 62)) 19; expect "restore" floating field 1 state
read -r x y w h < <(winrect)
drag $((x + w - 3)) $((y + h - 3)) $((x + 357)) $((y + h - 3))
expect "narrow" true st 'w["width"] < 380'
sleep 0.5; shot narrow
at 78 19; is "tabs fold into a menu" menu 'w["overlay"]'
key Escape
key ctrl+h; is "history over the keys" true 'a["history_open"]'
shot narrow-history
key Escape
read -r _ _ w h < <(winrect)
key ctrl+q
for _ in $(seq 50); do kill -0 $app 2>/dev/null || break; sleep 0.1; done
! kill -0 $app 2>/dev/null || fail "Ctrl+Q did not end it"
[[ ! -e $XDG_RUNTIME_DIR/nexus-calculator-$sock.sock ]] || fail "socket left behind"
start
read -r _ _ w2 h2 < <(winrect)
[[ "$w2 $h2" == "$w $h" ]] || fail "size not kept: $w $h, then $w2 $h2"
# Live theme and light-mode shots of every page, plus 640x480.
shot before-light
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
expect "light" false st 's["dark"]'
sleep 0.5; shot after-light
[[ $(differ before-light after-light) -gt 10000 ]] || fail "theme did not change on screen"
read -r x y w h < <(winrect)
drag $((x + w - 3)) $((y + h - 3)) $((x + 637)) $((y + 477))
expect "640x480" true st '630 <= w["width"] <= 650 and 470 <= w["height"] <= 490'
shot size-640x480
# At this size the number above the keys is whole: the last rows of its area,
# below the digits, are plain background.
whole() { # name area-bottom
    local x y _w _h colours
    read -r x y _w _h < <(winrect)
    sleep 0.3; shot "$1"
    colours=$(convert "$out/$1.png" -crop "390x3+$((x + 20))+$((y + $2 - 3))" +repage -format %k info:)
    [[ "$colours" == 1 ]] || fail "$1: the number is cut ($colours colours at its foot)"
    colours=$(convert "$out/$1.png" -crop "390x50+$((x + 20))+$((y + $2 - 53))" +repage -format %k info:)
    ((colours > 1)) || fail "$1: no number where it was looked for"
}
for page in "1 standard 132" "2 scientific 132" "3 programmer 120"; do
    read -r n name foot <<<"$page"
    key "ctrl+$n"; key Escape
    whole "$name-empty-small" "$foot"
    run '12345*6789'; key Return
    whole "$name-answer-small" "$foot"
done
key ctrl+1; key Escape
key ctrl+1; sleep 0.2; shot standard-light
key ctrl+2; sleep 0.2; shot scientific-light
key ctrl+3; sleep 0.2; shot programmer-light
key ctrl+4; sleep 0.2; shot convert-light
key ctrl+5; sleep 0.2; shot date-light
key ctrl+6; sleep 0.2; shot money-light
key ctrl+7; sleep 0.2; shot graph-light
# Idle means no frames.
sleep 2.5
draws() { dbg stats | python3 -c 'import json,sys; print(json.load(sys.stdin)["draws"])'; }
d0=$(draws); f0=$(stat_of frames); sleep 3; d1=$(draws); f1=$(stat_of frames)
echo "   idle 3 s: $((d1 - d0)) app frames, $((f1 - f0)) screen frames; PSS $(pss $app) MB"
# Asking is itself a message, which iced answers with one frame.
((d1 - d0 <= 1)) || fail "draws while idle"
kill $app
! grep -q panicked "$out/calc.log" || fail "a panic was logged"
# The calculator key of a keyboard.
PATH="$bin:$PATH" start_shell
xdotool key XF86Calculator
expect "calculator key" 1 sh -c "'$bin/nexus-msg' windows | grep -c org.nexusos.Calculator"
pkill -x nexus-calc || true
kill "$shell_pid"
stop_comp
pass "calc"
