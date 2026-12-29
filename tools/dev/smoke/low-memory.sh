#!/usr/bin/env bash
# Memory runs out (docs/low-memory.md). The kernel's figures are files written
# here, so nothing has to run out; the program that "takes the memory" is a
# small terminal with a child that holds some.
source "$(dirname "$0")/lib.sh"

fake="$XDG_RUNTIME_DIR/kernel"
mkdir -p "$fake"
# mem AVAILABLE_MB SWAPFREE_MB: an 8 GB computer with 4 GB of swap.
mem() {
    printf 'MemTotal: %d kB\nMemAvailable: %d kB\nSwapTotal: %d kB\nSwapFree: %d kB\n' \
        $((8192 * 1024)) $(($1 * 1024)) $((4096 * 1024)) $(($2 * 1024)) >"$fake/meminfo.new"
    mv "$fake/meminfo.new" "$fake/meminfo"
}
mem 6000 4096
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

# A program that holds 300 MB and writes down every signal that asks it to end.
cat >"$out/hog.py" <<'PY'
import signal, sys, time
held = bytearray(b"x") * (300 << 20)
def asked(n, _):
    open(sys.argv[1], "a").write(f"{signal.Signals(n).name}\n")
for s in (signal.SIGTERM, signal.SIGINT, signal.SIGQUIT):
    signal.signal(s, asked)
open(sys.argv[2], "w").close()
while True:
    time.sleep(0.2)
PY
open_foot 1 --app-id=Photos python3 "$out/hog.py" "$out/signals" "$out/ready"
for _ in $(seq 100); do [[ -e $out/ready ]] && break; sleep 0.1; done
sleep 1
shot 0-before

# Heavy but fine: little free, swap nearly empty.
mem 900 3900
sleep 4
shot 1-heavy
[[ $(differ 0-before 1-heavy) -lt 2000 ]] || fail "heavy use brought something up (see 1-heavy.png)"
mem 900 900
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
mem 6000 4096
printf 'oom_kill 1\n' >"$fake/vmstat"
sleep 2
shot 4-ended
[[ $(differ 3-list 4-ended) -gt 5000 ]] || fail "nothing said after the kernel ended something"
pass "said after the kernel ended something"
