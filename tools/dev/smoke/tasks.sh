# The task manager: the four pages by keyboard, a real process ended, one that
# will not end, and what it costs to leave it open.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_TASKS_DEBUG=$XDG_RUNTIME_DIR/tasks.sock XDG_DATA_HOME=$HOME/data
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_CONFIG_HOME/autostart" "$XDG_DATA_HOME"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
printf '[Desktop Entry]\nType=Application\nName=Aaa sync\nExec=true\n' >"$XDG_CONFIG_HOME/autostart/sync.desktop"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_TASKS_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin)
w=next((x for x in s["windows"] if x["focused"]), s["windows"][-1]); a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
nwin() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }
run() { xdotool type --delay 15 -- "$1"; sleep 0.3; }
is() { expect "$1" "$2" st "$3"; }

start_comp a
# Two programs to work on, with names of their own.
cp /bin/sleep "$HOME/nxpolite"
cp /bin/bash "$HOME/nxstubborn"
"$HOME/nxpolite" 300 & polite=$!
"$HOME/nxstubborn" -c 'trap "" TERM; while :; do sleep 1; done' & stubborn=$!
env WAYLAND_DISPLAY="$sock" "$bin/nexus-tasks" >>"$out/tasks.log" 2>&1 &
app=$!
for _ in $(seq 100); do dbg state >/dev/null 2>&1 && [[ $(nwin) -ge 1 ]] && break; sleep 0.05; done
sleep 2
expect "app id" org.nexusos.TaskManager field 1 app_id
echo "   first frame after $(dbg stats | python3 -c 'import json,sys;s=json.load(sys.stdin);print(s["first_draw_ms"],"ms, PSS",s["pss_kb"]//1024,"MB")')"
is "read" true 'a["samples"] >= 2 and a["processes"] > 5 and a["memory_total"] > 0'
shot processes-dark

run nxpolite; echo "   typed: $(st 'a["search"]')"; is "searched" 1 'a["rows"]'
key Down; is "selected" nxpolite 'a["selected"]'
key shift+F10; sleep 0.4; shot menu-dark
key Escape
key Delete
for _ in $(seq 50); do kill -0 "$polite" 2>/dev/null || break; sleep 0.1; done
kill -0 "$polite" 2>/dev/null && fail "the process asked to end still runs"
key Escape; key ctrl+f; key ctrl+a; run nxstubborn; key Down; is "stubborn" nxstubborn 'a["selected"]'
key Delete; sleep 6.5
kill -0 "$stubborn" 2>/dev/null || fail "it ignores the request"
shot endnow-dark
# The question's last button ends it now.
key Tab; key Tab; key Return
for _ in $(seq 50); do kill -0 "$stubborn" 2>/dev/null || break; sleep 0.1; done
kill -0 "$stubborn" 2>/dev/null && fail "end now did not end it"

key Escape; key ctrl+2; sleep 3; is "performance" Performance 'a["page"]'
is "has processor and memory" true '"Processor" in a["metrics"] and "Memory" in a["metrics"]'
shot performance-dark
key Down; key Right; shot memory-dark
key ctrl+3; sleep 1.5; is "start-up" true '["Aaa sync", True] in a["startup"]'
key space; sleep 1; is "switched off" true '["Aaa sync", False] in a["startup"]'
grep -q '^Hidden=true' "$XDG_CONFIG_HOME/autostart/sync.desktop" || fail "not hidden"
shot startup-dark
key ctrl+4; sleep 1.5; is "services" Services 'a["page"]'
shot services-dark
key ctrl+1; sleep 1

# What it costs while open, over ten seconds.
ticks() { awk '{print $14+$15}' "/proc/$app/stat"; }
a=$(ticks); sleep 10; b=$(ticks)
echo "   open: $(python3 -c "import os;print(f'{($b-$a)/os.sysconf(\"SC_CLK_TCK\")*10:.2f}')")% of one core, PSS $(dbg stats | python3 -c 'import json,sys;print(json.load(sys.stdin)["pss_kb"]//1024)') MB"
# Not at all while hidden.
key super+ctrl+d
sleep 1.5; n=$(st 'a["samples"]'); sleep 3; m=$(st 'a["samples"]')
echo "   readings while hidden: $((m - n))"
[[ $((m - n)) -le 1 ]] || fail "it reads while hidden"
key super+ctrl+F4
sleep 0.5
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 1.5; shot processes-light
kill "$app"; wait "$app" 2>/dev/null || true
stop_comp
pass "task manager"
