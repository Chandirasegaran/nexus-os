# The installer's window against a stand-in engine: every screen by keyboard and
# mouse, the failures, no sleep or lock while installing.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_SETUP_DEBUG=$XDG_RUNTIME_DIR/setup.sock XDG_DATA_HOME=$HOME/data
export NEXUS_SETUP_ENGINE="python3 $root/tools/dev/smoke/setup-engine.py" FAKE_OUT="$out/engine.log"
export NEXUS_SETUP_LOG="$out/engine.log"
conf="$XDG_CONFIG_HOME/nexus/settings.toml"
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = true\n' >"$conf"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_SETUP_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin); w=s["windows"][-1]; a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
winrect() {
    msg windows | python3 -c 'import json,sys
ws=json.load(sys.stdin)["windows"]; r=ws[-1]["rect"]; print(r["x"],r["y"],r["w"],r["h"])'
}
at() { local x y _w _h; read -r x y _w _h < <(winrect); move $((x + $1)) $((y + $2)); xdotool click 1; sleep 0.4; }
next_button() { local _x _y w h; read -r _x _y w h < <(winrect); at $((w - 70)) $((h - 30)); }
run() { xdotool type --delay 12 -- "$1"; sleep 0.3; }
is() { expect "$1" "$2" st "$3"; }
# Tab until the focus is $1.
to() {
    for _ in $(seq 40); do [[ $(st 'a["focus"]') == "$1" ]] && return 0; key Tab; done
    fail "cannot reach $1 by keyboard (at $(st 'a["focus"]'))"
}

start_comp a
start() {
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-setup" >>"$out/setup.log" 2>&1 &
    app=$!
    for _ in $(seq 60); do dbg state >/dev/null 2>&1 && break; sleep 0.1; done
    sleep 0.8
}
stop() { kill $app 2>/dev/null || true; wait $app 2>/dev/null || true; rm -f "$NEXUS_SETUP_DEBUG"; }
start
expect "app id" org.nexusos.Setup field 1 app_id
is "welcome" Welcome 'a["screen"]'
is "disks were read at the start" true 'a["probed"]'
shot 1-welcome
key Return
is "Enter on Install" Keyboard 'a["screen"]'
to 'Layout(3)'; key Return; is "Tamil99 chosen" 3 'a["layout"]'
expect "layout applied to the session" 1 grep -c 'variant = "tamilnet,"' "$conf"
to 'Layout(0)'; key Return
to TryField; run 'hello'
shot 2-keyboard
next_button; is "Next by mouse" Network 'a["screen"]'
shot 3-network
key Return; is "skip" Where 'a["screen"]'
is "the free space is suggested first after Windows" 0 'a["row"]'
is "choices" "['alongside-windows', 'alongside-linux', 'use-free-space', 'erase-disk', 'manual']" '[r["mode"] for r in a["rows"]]'
is "the encrypted one is refused with a reason" linux-layout 'a["rows"][1]["refused"]'
to 'Row(2)'; key Return; is "free space by keyboard" 2 'a["row"]'
is "all of it by default" 125 'a["size"]'
to Size; key Left Left; is "slider by keys" 123 'a["size"]'
shot 4-where
# Erasing wants the disk's name.
to 'Row(3)'; key Return; to Next; key Return
is "erase needs the name" Where 'a["screen"]'
to EraseWord; run 'vdb'; to Next; key Return; is "wrong name" Where 'a["screen"]'
is "and says so" "Type the disk's name to erase it." 'a["missing"]'
shot 4-erase
to EraseWord; key ctrl+a; run 'vda'; is "right name" "" 'a["missing"]'
# Encryption wants the passphrase twice.
to Encrypt; key space; to Passphrase; run 'long passphrase'; to Passphrase2; run 'long passphrasf'
is "passphrases differ" "The passphrases differ." 'a["missing"]'
to Encrypt; key space
to 'Row(2)'; key Return; to Next; key Return
is "you" You 'a["screen"]'
is "name field has the keyboard" Name 'a["focus"]'
run 'Asha Rani'; is "account from the name" asha 'a["username"]'
is "computer from the name" asha-pc 'a["hostname"]'
to Password; run 'Secret-pass-42'; to Password2; run 'Secret-pass-4'
is "passwords differ" "The passwords differ." 'a["missing"]'
run '2'; is "same" "" 'a["missing"]'
to ZoneSearch; run 'kolk'; to 'Zone(0)'; key Return; is "zone by search" Asia/Kolkata 'a["zone"]'
shot 5-you
to Next; key Return; is "extras" Extras 'a["screen"]'
to Fonts; key space
shot 6-extras
to Next; key Return
is "check" Check 'a["screen"]'
is "the button says what it does" "Install beside Windows 11 and Pop!_OS 24.04 LTS" '(a["plan"] or {}).get("button")'
grep -q '"size_gib": 123' "$out/engine.log" && fail "the old size was sent"
grep -q '"mode": "use-free-space"' "$out/engine.log" || fail "mode not sent"
grep -q '"microsoft_fonts": true' "$out/engine.log" || fail "fonts not sent"
grep -q 'Secret-pass' "$out/engine.log" && fail "a password reached the plan"
grep -q ' apply ' "$out/engine.log" && fail "written before the last question"
shot 7-check
printf '[appearance]\ndark = false\n' >"$conf.new"; cat "$conf" | python3 -c 'import sys,re; print(sys.stdin.read().replace("dark = true","dark = false"),end="")' >"$conf.new"; mv "$conf.new" "$conf"
expect "light" false st 's["dark"]'
sleep 0.6; shot 7-check-light
next_button
is "installing" Installing 'a["screen"]'
is "progress arrives" true 'a["percent"] >= 3'
expect "no lock while installing" 1 grep -c 'lock_after_s = 0' "$conf"
grep -q 'screen_off_after_s = 0' "$conf" || fail "the screen may go off"
to Log; key Return; sleep 0.3; shot 8-installing
key ctrl+q; is "closing asks" dialog 'w["overlay"]'
key Return; is "and can be kept open" "" 'w["overlay"]'
is "done" Done 'a["screen"]'
is "installed" true 'a["outcome"]["installed"]'
grep -q 'password-on-stdin 14' "$out/engine.log" || fail "the password did not go through stdin"
! grep -q 'lock_after_s' "$conf" || fail "the power settings were not put back"
shot 9-done
to SaveLog; key Return; is "the log is saved" true '"Saved to" in (a["saved"] or "")'
[[ -s $HOME/nexusos-installer.log ]] || fail "no log copy"
# Idle means no frames.
sleep 2.5
draws() { dbg stats | python3 -c 'import json,sys; print(json.load(sys.stdin)["draws"])'; }
d0=$(draws); sleep 3; d1=$(draws)
((d1 - d0 <= 1)) || fail "draws while idle ($((d1 - d0)))"
echo "   PSS $(pss $app) MB"
stop

# A refusal, a failure and an engine that dies: words, and no harm.
through() { # up to the Check screen, by keys
    key Return; to Next; key Return; key Return; to Next; key Return
    run 'Asha'; to Password; run 'x-pass-word'; to Password2; run 'x-pass-word'; to Next; key Return
    to Next; key Return
    is "at check" Check 'a["screen"]'
}
for mode in refuse fail die; do
    export FAKE_MODE=$mode
    start; through
    case $mode in
    refuse)
        is "refusal shown" changed '(a["plan"] or {}).get("refused")'
        to Next; key Return; is "cannot install" Check 'a["screen"]'
        shot refused ;;
    *)
        expect "plan" true st 'bool((a["plan"] or {}).get("button"))'
        to Next; key Return
        is "$mode: failed" false '(a["outcome"] or {}).get("installed")'
        sleep 0.4; shot "$mode" ;;
    esac
    if [[ $mode == die ]]; then
        is "says it stopped" true '"stopped unexpectedly" in a["outcome"]["message"]'
    fi
    if [[ $mode == fail ]]; then
        is "says what state the disk is in" true '"start as before" in a["outcome"]["disk_state"]'
    fi
    stop
done
# A full stick and nowhere else to write: words, and no harm.
export FAKE_MODE=
HOME=/proc/nexus-full start
through
expect "plan" true st 'bool((a["plan"] or {}).get("button"))'
to Next; key Return
is "installed again" Done 'a["screen"]'
to SaveLog; key Return
is "a log that cannot be saved says where it is" true '"could not be copied" in (a["saved"] or "")'
stop
! grep -q panicked "$out/setup.log" || fail "a panic was logged"
stop_comp
pass "setup"
