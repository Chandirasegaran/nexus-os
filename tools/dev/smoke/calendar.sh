# The Calendar, with keys and clicks, checked through its debug socket.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_CALENDAR_DEBUG=$XDG_RUNTIME_DIR/calendar.sock XDG_DATA_HOME=$HOME/data TZ=Asia/Kolkata
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME/nexus"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
app_bin=$bin/nexus-calendar
cals=$XDG_DATA_HOME/nexus/calendars

# st EXPR: a Python expression over the state; w is the focused window, a its app.
st() {
    python3 -c 'import socket,os,sys,json
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_CALENDAR_DEBUG"]); s.sendall(b"state\n")
s=json.loads(s.makefile().read())
w=next((x for x in s["windows"] if x["focused"]), s["windows"][-1]); a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
is() { expect "$1" "$2" st "$3"; }
run() { sleep 0.3; xdotool type --delay 20 -- "$1"; sleep 0.3; }
start() {
    env WAYLAND_DISPLAY="$sock" "$app_bin" "$@" >>"$out/calendar.log" 2>&1 &
    app=$!
    for _ in $(seq 60); do st 'a["view"]' >/dev/null 2>&1 && break; sleep 0.1; done
    sleep 0.8
}
tomorrow=$(date -d tomorrow +%F)

start_comp a
start
expect "app id" org.nexusos.Calendar field 1 app_id
is "month first" Month 'a["view"]'
shot empty

# The new-event line fills the fields.
key q; run 'Lunch 1 pm tomorrow @ Canteen'; key Return
is "title" Lunch 'a["editor"]["title"]'
is "place" Canteen 'a["editor"]["place"]'
expect "time" 13:00 st 'a["editor"]["start"].split()[-1]'
shot editor
key Return
is "saved" True '"'"$tomorrow"' 13:00 Lunch" in a["events"] and "True"'
grep -q '^SUMMARY:Lunch' "$cals"/Personal/*.ics || fail "no file for Lunch"
pass "quick entry, saved as .ics"

# A repeating event: change only one, then delete only one.
key q; run 'Standup every day 9:15'; key Return
is "repeats" Daily 'a["editor"]["repeat"]'
key Return
is "today's" True 'any(e.endswith("09:15 Standup") for e in a["events"]) and "True"'
many=$(st 'sum("Standup" in e for e in a["events"])')
key Tab; is "picked" 0 'a["pick"]'
key Return; is "edit" Standup 'a["editor"]["title"]'
run ' moved'; key Return
is "asks which" dialog 'w["overlay"]'
shot ask-which
# Cancel goes back to the title, still typed in; the question comes again.
key Escape
is "back in the editor" "Standup moved" 'a["editor"]["title"]'
run '!'; is "still typed in" "Standup moved!" 'a["editor"]["title"]'
key BackSpace; key Return
is "asks again" dialog 'w["overlay"]'
key Return
is "one changed" 1 'sum("Standup moved" in e for e in a["events"])'
is "others stay" "$((many - 1))" 'sum(e.endswith("Standup") for e in a["events"])'
grep -q '^RECURRENCE-ID' "$cals"/Personal/*.ics || fail "no exception written"
key Tab; key Delete
is "delete asks" dialog 'w["overlay"]'
key Return
is "one deleted" "$((many - 1))" 'sum("Standup" in e for e in a["events"])'
grep -q '^EXDATE' "$cals"/Personal/*.ics || fail "no EXDATE written"
pass "one repeat changed, one deleted"

# Opening a file asks, then adds; London's 9:00 is 14:30 here.
cat >"$XDG_RUNTIME_DIR/in.ics" <<NX_ICS
BEGIN:VCALENDAR
VERSION:2.0
BEGIN:VEVENT
UID:from-outside
DTSTART;TZID=Europe/London:$(date +%Y%m%d)T090000
DTEND;TZID=Europe/London:$(date +%Y%m%d)T100000
SUMMARY:London call
X-KEEP:yes
END:VEVENT
END:VCALENDAR
NX_ICS
env WAYLAND_DISPLAY="$sock" "$app_bin" "$XDG_RUNTIME_DIR/in.ics" >>"$out/calendar.log" 2>&1 || fail "second start"
is "import asks" dialog 'w["overlay"]'
key Return
expected=$(TZ=Asia/Kolkata date -d "TZ=\"Europe/London\" $(date +%F) 09:00" +'%H:%M')
is "imported" True 'any(e.endswith("'"$expected"' London call") for e in a["events"]) and "True"'
grep -q '^X-KEEP:yes' "$cals/Personal/from-outside.ics" || fail "unknown line lost"
# A file put there by another program is seen.
sed 's/London call/Dropped in/; s/from-outside/dropped/' "$XDG_RUNTIME_DIR/in.ics" >"$cals/Personal/dropped.ics"
is "watched" True 'any("Dropped in" in e for e in a["events"]) and "True"'
pass "import, unknown lines kept, folder watched"

shot month
key 2; is "week" Week 'a["view"]'; sleep 0.5; shot week
key 3; is "day" Day 'a["view"]'; sleep 0.5; shot day
key 4; is "list" List 'a["view"]'; sleep 0.5; shot list
key 1; key Right; is "right is the next day" "$tomorrow" 'a["day"]'
key Home; is "today" "$(date +%F)" 'a["day"]'
month=$(st 'a["day"][:7]')
key Next; expect "next month" true st 'a["day"][:7] != "'"$month"'"'
key Prior; is "and back" "$month" 'a["day"][:7]'
key n; is "new" True 'a["editor"]["new"] and "True"'
key Escape; is "Escape closes" "" 'a["editor"]'

# Light and small.
kill "$app"; wait "$app" 2>/dev/null || true
printf '[appearance]\ndark = false\n[calendar]\nweek_numbers = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
printf '{"width":640,"height":480}' >"$XDG_DATA_HOME/nexus/calendar-window.json"
start
is "small" 640 'int(w["width"])'
is "small and low" 480 'int(w["height"])'
shot small-month
key 2; sleep 0.5; shot small-week
key 4; sleep 0.5; shot small-list
key 1; key n; sleep 0.5; shot small-editor
key Escape
pass "views, keys, light at 640x480"
