# The Clock and nexus-remind, checked through the debug socket and the desktop's
# notification service.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_CLOCK_DEBUG=$XDG_RUNTIME_DIR/clock.sock XDG_DATA_HOME=$HOME/data TZ=Asia/Kolkata
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME/nexus"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
app_bin=$bin/nexus-clock
data=$XDG_DATA_HOME/nexus

st() {
    python3 -c 'import socket,os,sys,json
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_CLOCK_DEBUG"]); s.sendall(b"state\n")
s=json.loads(s.makefile().read())
w=next((x for x in s["windows"] if x["focused"]), s["windows"][-1]); a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
is() { expect "$1" "$2" st "$3"; }
run() { sleep 0.3; xdotool type --delay 20 -- "$1"; sleep 0.3; }
start() {
    env WAYLAND_DISPLAY="$sock" "$app_bin" >>"$out/clock.log" 2>&1 &
    app=$!
    for _ in $(seq 60); do st 'a["tab"]' >/dev/null 2>&1 && break; sleep 0.1; done
    sleep 0.8
}
remind() { env "$bin/nexus-remind" >>"$out/remind.log" 2>&1 & remind_pid=$!; }
close_note() {
    python3 -c 'import dbus,sys
o=dbus.SessionBus().get_object("org.freedesktop.Notifications","/org/freedesktop/Notifications")
o.CloseNotification(dbus.UInt32(int(sys.argv[1])),dbus_interface="org.freedesktop.Notifications")' "$1"
}
waiting() { kill -0 "$remind_pid" 2>/dev/null && echo yes || echo no; }

start_comp a
start
expect "app id" org.nexusos.Clock field 1 app_id
is "starts with the world" World 'a["tab"]'
key slash; run 'tokyo'; key Return
is "a city" "['Tokyo']" 'a["places"]'
shot world
# Another city could be typed; Escape leaves the field.
key Escape

key 2; key n; is "new alarm" True 'a["editing"] and "True"'
key ctrl+a; run '06'; key Tab; key ctrl+a; run '45'; shot alarm-sheet
key Return
is "alarm kept" "['06:45 on ']" 'a["alarms"]'
grep -q '"hour": 6' "$data/clock/clock.json" || fail "alarm not saved"
key Down; key space; is "off" "['06:45 off ']" 'a["alarms"]'
key space; is "on" "['06:45 on ']" 'a["alarms"]'
shot alarms
pass "world clock and alarms"

key 4; key space; sleep 0.5; key l; sleep 0.3; key space
is "stopped" False 'a["running"] or "False"'
is "one lap" 1 'a["laps"]'
expect "counted" true st 'a["total"] >= 700'
shot stopwatch
pass "stopwatch"

# Where the computer cannot wake itself, the alarms page says so.
kill "$app"; wait "$app" 2>/dev/null || true
mkdir -p "$out/no-rtc"
NEXUS_SYSFS=$out/no-rtc start
key 2; is "no wake" False 'a["wakes"] or "False"'
shot no-wake
key 4

# The timer set in the window rings with the window closed.
remind; wait "$remind_pid" || fail "nexus-remind failed: $(cat "$out/remind.log")"
conf=$XDG_RUNTIME_DIR/systemd/user/nexus-remind.timer.d/next.conf
grep -q '^OnCalendar=.* UTC$' "$conf" || fail "no next time for the timer"
start_shell
key 3
is "timers tab" Timers 'a["tab"]'
key n; run '0:03'; key Return
is "running" "['3 running']" 'a["timers"]'
shot timer
kill "$app"; wait "$app" 2>/dev/null || true
sleep 3.5
remind
expect "waits for an answer" yes waiting
sleep 1.5; shot ringing
close_note 1
expect "ends when answered" no waiting
pass "a timer rings without the window, and the service ends"

# What passed while nothing ran is said once, and not waited for.
python3 - "$data" <<'NX_PY'
import json,sys,time,datetime
d=sys.argv[1]; now=datetime.datetime.now()
then=now-datetime.timedelta(hours=1)
clock={"alarms":[{"id":9,"hour":then.hour,"minute":then.minute,"days":127,"label":"Early one","on":True,"since":int(time.time())-86400}]}
json.dump(clock,open(d+"/clock/clock.json","w"))
old=datetime.datetime.now(datetime.timezone.utc)-datetime.timedelta(hours=2)
json.dump({"last":old.strftime("%Y-%m-%dT%H:%M:%SZ")},open(d+"/remind/state.json","w"))
NX_PY
remind
expect "missed is not waited for" no waiting
sleep 1; shot missed
pass "missed alarm"

# A calendar reminder, with its snooze kept for later.
mkdir -p "$data/calendars/Personal"
cat >"$data/calendars/Personal/soon.ics" <<NX_ICS
BEGIN:VCALENDAR
BEGIN:VEVENT
UID:soon
DTSTART:$(date -d '+4 seconds' +%Y%m%dT%H%M%S)
SUMMARY:Water the plants
BEGIN:VALARM
ACTION:DISPLAY
TRIGGER:PT0S
END:VALARM
END:VEVENT
END:VCALENDAR
NX_ICS
remind; wait "$remind_pid" || fail "nexus-remind failed"
sleep 4.5
remind
expect "reminder waits" yes waiting
sleep 1.5; shot reminder
kill "$remind_pid"; wait "$remind_pid" 2>/dev/null || true
pass "calendar reminder"

# Light and small.
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
printf '{"width":640,"height":480}' >"$data/clock-window.json"
kill "$shell_pid"; wait "$shell_pid" 2>/dev/null || true
start
key 1; sleep 0.5; shot small-world
key 2; sleep 0.3; shot small-alarms
key n; sleep 0.5; shot small-sheet
key Escape; key 3; key n; run '25'; key Return; sleep 0.5; shot small-timers
key Tab; key 4; key space; sleep 1; key l; sleep 0.3; shot small-stopwatch
pass "light at 640x480"
