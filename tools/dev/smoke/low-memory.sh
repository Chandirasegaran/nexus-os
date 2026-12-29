#!/usr/bin/env bash
# Memory runs out (docs/low-memory.md). The kernel's figures are files written
# here, so nothing has to run out; the program that "takes the memory" is a
# small terminal with a child that holds some.
source "$(dirname "$0")/lib.sh"

fake="$XDG_RUNTIME_DIR/kernel"
mkdir -p "$fake"
# mem AVAILABLE_MB SWAPFREE_MB: a 2 GB computer with 2 GB of swap.
mem() {
    printf 'MemTotal: %d kB\nMemAvailable: %d kB\nSwapTotal: %d kB\nSwapFree: %d kB\n' \
        $((2048 * 1024)) $(($1 * 1024)) $((2048 * 1024)) $(($2 * 1024)) >"$fake/meminfo.new"
    mv "$fake/meminfo.new" "$fake/meminfo"
}
mem 1500 2048
: >"$fake/pressure"
: >"$fake/vmstat"

# Both looks: the pictures are to be looked at.
dark=${NEXUS_DARK:-false}
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = %s\n' "$dark" >"$XDG_CONFIG_HOME/nexus/settings.toml"
start_comp "" NEXUS_XWAYLAND=0
mkdir -p "$XDG_RUNTIME_DIR/bin"
ln -s "$bin/nexus-tasks" "$XDG_RUNTIME_DIR/bin/nexus-tasks"
start_shell NEXUS_MEMINFO="$fake/meminfo" NEXUS_PRESSURE="$fake/pressure" NEXUS_VMSTAT="$fake/vmstat"

# A program that holds 300 MB, takes more while the file named last is there,
# and writes down every signal that asks it to end.
cat >"$out/hog.py" <<'PY'
import os, signal, sys, time
held = bytearray(b"x") * (300 << 20)
def asked(n, _):
    open(sys.argv[1], "a").write(f"{signal.Signals(n).name}\n")
for s in (signal.SIGTERM, signal.SIGINT, signal.SIGQUIT):
    signal.signal(s, asked)
open(sys.argv[2], "w").close()
more = []
while True:
    if len(sys.argv) > 3 and os.path.exists(sys.argv[3]) and len(more) < 30:
        more.append(bytearray(b"x") * (10 << 20))
    time.sleep(0.2)
PY
open_foot 1 --app-id=Photos python3 "$out/hog.py" "$out/signals" "$out/ready"
for _ in $(seq 100); do [[ -e $out/ready ]] && break; sleep 0.1; done
sleep 1
shot 0-before

# Heavy but fine: little free, swap nearly empty.
mem 300 1900
sleep 4
shot 1-heavy
[[ $(differ 0-before 1-heavy) -lt 2000 ]] || fail "heavy use brought something up (see 1-heavy.png)"
mem 350 600
sleep 3
shot 2-warning
[[ $(differ 1-heavy 2-warning) -gt 10000 ]] || fail "no warning (see 2-warning.png)"
pass "a warning, and none while there is room"

# The button opens the list of what runs, sorted by memory.
click 1023 697
for _ in $(seq 100); do msg windows | grep -q org.nexusos.TaskManager && break; sleep 0.1; done
msg windows | grep -q org.nexusos.TaskManager || fail "no list to choose from"
sleep 3
shot 3-list
kill -0 "$foot_pid" || fail "the program was ended"
[[ ! -e $out/signals ]] || fail "the program was asked to end: $(cat "$out/signals")"
pass "Choose what to close opens the list; nothing was ended"

# The kernel ended something: said after the fact.
mem 1500 2048
printf 'oom_kill 1\n' >"$fake/vmstat"
sleep 2
shot 4-ended
[[ $(differ 3-list 4-ended) -gt 5000 ]] || fail "nothing said after the kernel ended something"
pass "said after the kernel ended something"

# ---- Just before it stops answering: paused, not closed.

# Every signal the shell and what it starts send.
strace -f -qq -e trace=kill,tkill,tgkill,pidfd_send_signal -e signal=none \
    -o "$out/strace.log" -p "$shell_pid" &
sleep 1
list=$(msg windows | python3 -c 'import json,sys; print(next(w["id"] for w in json.load(sys.stdin)["windows"] if w["app_id"]=="org.nexusos.TaskManager"))')
msg close "$list"
kill "$foot_pid"
mem 1500 2048
sleep 2

# An app with a window of its own (foot under another name is not a terminal).
cp "$(command -v foot)" "$out/hogapp"
ids=1
start_hog() { # name of its files, then the words before it (a shell, or none)
    local n=$1
    shift
    rm -f "$out/grow"
    ids=$((ids + 2))
    env WAYLAND_DISPLAY="$sock" WAYLAND_DEBUG=client choom -n 200 -- "$@" >"$out/$n.log" 2>&1 &
    foot_pid=$!
    for _ in $(seq 100); do [[ -e $out/$n.ready ]] && break; sleep 0.1; done
    sleep 1.5
}
state() { sed 's/.*) //' "/proc/$1/stat" 2>/dev/null | cut -c1; }
child() { pgrep -P "$1" | head -n 1; }
fill() { touch "$out/grow"; sleep 1; mem 100 200; }
# Where the buttons of the question are.
goes_on=(980 697)
second=(1075 697)

start_hog app "$out/hogapp" --app-id=Photos python3 "$out/hog.py" "$out/app.signals" "$out/app.ready" "$out/grow"
job=$(child "$foot_pid")
fill
expect "the program that fills the memory is paused" T state "$foot_pid"
expect "with what it started" T state "$job"
sleep 2
shot 5-paused
# Using its window must not break it.
for x in $(seq 350 7 900); do echo "mousemove $x 300 sleep 0.001"; done | xdotool -
xdotool type --delay 2 "while it is paused"
alive "with a paused program"
mem 100 200
click "${goes_on[@]}"
expect "Continue lets it go on" S state "$foot_pid"
expect "all of it" S state "$job"
sleep 4
[[ $(state "$foot_pid") == S ]] || fail "paused again right after Continue"
shot 6-continued
[[ ! -e $out/app.signals ]] || fail "it was asked to end: $(cat "$out/app.signals")"
kill "$foot_pid"
mem 1500 2048
pass "paused, and Continue lets it go on"

# Close: the window's own close, so that a program can ask to save.
sleep 2
start_hog close "$out/hogapp" --app-id=Photos python3 "$out/hog.py" "$out/close.signals" "$out/close.ready" "$out/grow"
fill
expect "paused" T state "$foot_pid"
sleep 2
click "${second[@]}"
wait_for "$out/close.log" 'xdg_toplevel[@#][0-9]+\.close\(\)'
for _ in $(seq 50); do kill -0 "$foot_pid" 2>/dev/null || break; sleep 0.1; done
! kill -0 "$foot_pid" 2>/dev/null || fail "the window did not close"
mem 1500 2048
pass "Close is the window's own close"

# A command in a terminal: it and its shell, never the terminal.
sleep 2
start_hog term foot bash -c "python3 '$out/hog.py' '$out/term.signals' '$out/term.ready' '$out/grow'; true"
shell_in=$(child "$foot_pid")
job=$(child "$shell_in")
fill
expect "the command is paused" T state "$job"
expect "and its shell" T state "$shell_in"
[[ $(state "$foot_pid") == S ]] || fail "the terminal was paused"
sleep 2
shot 7-terminal
mem 1500 2048
expect "it goes on by itself when there is room" S state "$job"
expect "and its shell" S state "$shell_in"
sleep 1
shot 8-room
kill "$foot_pid"
pass "in a terminal only what runs in it, and on by itself"

# The shell dies: nothing stays paused.
sleep 2
start_hog died "$out/hogapp" --app-id=Photos python3 "$out/hog.py" "$out/died.signals" "$out/died.ready" "$out/grow"
job=$(child "$foot_pid")
fill
expect "paused" T state "$foot_pid"
! grep -E 'SIG(TERM|KILL|INT|HUP|QUIT)' "$out/strace.log" || fail "a signal to end was sent"
grep -q SIGSTOP "$out/strace.log" || fail "the signals were not seen"
kill -KILL "$shell_pid"
expect "goes on when the shell is killed" S state "$foot_pid"
expect "all of it" S state "$job"
[[ ! -e $out/died.signals ]] || fail "it was asked to end"
kill "$foot_pid"
pass "a shell that dies leaves nothing paused; nothing was ever ended"

# Signing out, sleeping and locking do not wait on a paused program.
sleep 2
start_shell NEXUS_MEMINFO="$fake/meminfo" NEXUS_PRESSURE="$fake/pressure" NEXUS_VMSTAT="$fake/vmstat"
sleep 1
start_hog lock "$out/hogapp" --app-id=Photos python3 "$out/hog.py" "$out/lock.signals" "$out/lock.ready" "$out/grow"
fill
expect "paused" T state "$foot_pid"
xdotool key super+l
expect "goes on before the screen locks" S state "$foot_pid"
kill "$foot_pid"
mem 1500 2048
# Behind the lock nobody could answer: nothing is paused there.
start_hog locked "$out/hogapp" --app-id=Photos python3 "$out/hog.py" "$out/locked.signals" "$out/locked.ready" "$out/grow"
fill
sleep 4
[[ $(state "$foot_pid") == S ]] || fail "paused while the screen is locked"
kill "$foot_pid"
pass "locking lets it go on first, and nothing is paused behind the lock"
