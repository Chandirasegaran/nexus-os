#!/usr/bin/env bash
# Numbers for the targets in docs/PLAN.md, ours beside foot and Ptyxis, all
# with software drawing under nexus-comp on Xvfb. Run through tests/run.sh.
# Set TERM_BIN to measure another build of ours.
# A 1920x1080 screen, for the full screen numbers.
sed 's/-screen 0 1280x800x24/-screen 0 1920x1080x24/; s|^root=.*|root=/src|' /src/tools/dev/smoke/lib.sh >/tmp/lib-fhd.sh
. /tmp/lib-fhd.sh

export ZDOTDIR=$HOME XDG_STATE_HOME=$HOME/state
export NEXUS_TERMINAL_DEBUG=$XDG_RUNTIME_DIR/term.sock
printf 'PROMPT="%%~ %%# "\n' >"$HOME/.zshrc"
mkdir -p "$HOME/.local/share/fonts" "$HOME/shim" "$XDG_CONFIG_HOME/nexus" "$XDG_CONFIG_HOME/foot" "$XDG_CONFIG_HOME/glib-2.0/settings"
cp /src/assets/fonts/*/*.ttf "$HOME/.local/share/fonts/" && fc-cache -f >/dev/null
printf '[general]\nrestore_session=false\nconfirm_close=false\n' >"$XDG_CONFIG_HOME/nexus/terminal.toml"
printf '[main]\nfont=Spline Sans Mono:size=12\ninitial-window-size-chars=92x26\n' >"$XDG_CONFIG_HOME/foot/foot.ini"
export GSETTINGS_BACKEND=keyfile GSK_RENDERER=cairo
printf "[org/gnome/Ptyxis]\nuse-system-font=false\nfont-name='Spline Sans Mono 12'\ndefault-columns=uint32 92\ndefault-rows=uint32 26\nrestore-session=false\nrestore-window-size=false\n" >"$XDG_CONFIG_HOME/glib-2.0/settings/keyfile"
cat >"$HOME/shim/systemd-run" <<'S'
#!/bin/sh
while [ $# -gt 0 ]; do case "$1" in --) shift; break ;; -*) shift ;; *) break ;; esac; done
exec "$@"
S
chmod +x "$HOME/shim/systemd-run"
export PATH="$HOME/shim:$PATH"
export DBUS_SESSION_BUS_ADDRESS="$(dbus-daemon --session --print-address=1 --fork)"

term=${TERM_BIN:-$bin/nexus-terminal}
big=$HOME/big.txt
python3 - "$big" <<'P'
import sys, random
random.seed(1)
words = "the quick brown fox jumps over the lazy dog 0123456789 {}[] -> error warning ok".split()
with open(sys.argv[1], "w") as f:
    size = 0
    while size < 100_000_000:
        line = " ".join(random.choice(words) for _ in range(random.randint(1, 18))) + "\n"
        f.write(line); size += len(line)
P

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_TERMINAL_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
now() { date +%s.%N; }
frames() { msg stats | python3 -c 'import json,sys; s=json.load(sys.stdin)["stats"]; print(s.get("frames", s.get("frames_total", 0)))'; }
tree_pss() { # every process of a terminal, without the shell in it
    local total=0 p
    for p in $(pgrep -f "$1"); do
        case $(cat /proc/$p/comm) in sh | zsh | sleep | dbus-run-sessio | bash) continue ;; esac
        total=$(python3 -c "print($total + $(pss "$p"))")
    done
    echo "$total"
}

start_comp
# The compositor starts at 1280x800.
comp_size() { xdotool windowsize "$(xdotool search --name '^NexusOS$' | head -n 1)" "$1" "$2"; sleep 1; }
n=0
# measure NAME PATTERN command... (the command takes "-e"-style trailing args via $EXEC)
measure() {
    local name=$1 pattern=$2
    shift 2
    n=$((n + 1))
    local t0 t1
    t0=$(now)
    env WAYLAND_DISPLAY="$sock" "$@" -e sh -c 'echo started >'"$HOME"'/up; exec zsh' >"$out/$name.log" 2>&1 &
    local pid=$!
    wait_for "$log" "window opened id=$n "
    for _ in $(seq 200); do [[ -e $HOME/up ]] && break; sleep 0.02; done
    t1=$(now)
    rm -f "$HOME/up"
    sleep 4
    echo "$name start: $(python3 -c "print(round(($t1-$t0)*1000))") ms to window and program"
    echo "$name memory (PSS, one tab): $(tree_pss "$pattern") MB"
    local f0 f1
    f0=$(msg stats); sleep 5; f1=$(msg stats)
    echo "$name idle, compositor stats before and after 5 s: $f0 | $f1"
    kill $pid 2>/dev/null || true
    pkill -f "$pattern" 2>/dev/null || true
    sleep 1
    # cat of 100 MB: from the start of cat until it returns.
    n=$((n + 1))
    rm -f "$HOME/done"
    env WAYLAND_DISPLAY="$sock" "$@" -e sh -c "sleep 1; date +%s.%N >$HOME/done.0; cat $big; date +%s.%N >$HOME/done; sleep 30" >>"$out/$name.log" 2>&1 &
    pid=$!
    wait_for "$log" "window opened id=$n "
    sleep 0.5
    [[ $name != nexus ]] || dbg clear >/dev/null
    for _ in $(seq 1200); do [[ -s $HOME/done ]] && break; sleep 0.1; done
    [[ -s $HOME/done ]] || fail "$name did not finish"
    echo "$name cat 100 MB: $(python3 -c "print(round($(cat $HOME/done)-$(cat $HOME/done.0),2))") s; PSS after: $(tree_pss "$pattern") MB"
    if [[ $name == nexus ]]; then
        dbg stats | python3 -c 'import json,sys
g=sorted(json.load(sys.stdin)["gaps_us"])
if g:
    print("nexus frames during cat: %d; gap median %.1f ms, 99th %.1f ms, worst %.1f ms; over 20 ms: %d, over 33 ms: %d" % (len(g)+1, g[len(g)//2]/1000, g[int(len(g)*.99)]/1000, g[-1]/1000, sum(x>20000 for x in g), sum(x>33400 for x in g)))'
    fi
    kill $pid 2>/dev/null || true
    pkill -f "$pattern" 2>/dev/null || true
    rm -f "$HOME/done" "$HOME/done.0"
    sleep 1
}

measure nexus 'nexus-terminal --standalone' "$term" --standalone
measure foot '^foot' foot
measure ptyxis '[p]tyxis' dbus-run-session -- ptyxis -s

# Latency inside our app: key written to the frame that shows the echo drawn.
n=$((n + 1))
client "$term" --standalone >"$out/latency.log" 2>&1 &
wait_for "$log" "window opened id=$n "
sleep 3
dbg clear >/dev/null
for i in $(seq 120); do xdotool type a; sleep 0.08; (( i % 40 == 0 )) && xdotool key ctrl+c && sleep 0.3; done
dbg stats | python3 -c 'import json,sys
l=sorted(json.load(sys.stdin)["latency_us"])
print("nexus latency, key to drawn frame (%d keys): median %.1f ms, 95th %.1f ms, worst %.1f ms (add up to one 16.7 ms refresh for the screen)" % (len(l), l[len(l)//2]/1000, l[int(len(l)*.95)]/1000, l[-1]/1000))'
xdotool key ctrl+c
pkill -f 'nexus-terminal --standalone' || true
sleep 1

# Endless output: frames on screen and the longest wait between two of them.
presented() { msg stats | python3 -c 'import json,sys; print(json.load(sys.stdin)["stats"]["frames"])'; }
for mode in window full-1280x800 full-1920x1080; do
    extra=
    [[ $mode == window ]] || extra=--fullscreen
    [[ $mode != full-1920x1080 ]] || comp_size 1920 1080
    client "$term" --standalone $extra -e sh -c "while :; do cat $big; done" >"$out/flood.log" 2>&1 &
    pid=$!
    sleep 4
    dbg clear >/dev/null
    a=$(presented); t0=$(now); sleep 8; b=$(presented); t1=$(now)
    dbg stats | python3 -c 'import json,sys
# Asking for the counts draws nothing by itself while output never stops.
g=sorted(json.load(sys.stdin)["gaps_us"])
print("flood %s: %.0f frames/s on screen; drawn gap median %.1f ms, 99th %.1f ms, worst %.1f ms (%d frames)" % (sys.argv[1], float(sys.argv[2]), g[len(g)//2]/1000, g[int(len(g)*.99)]/1000, g[-1]/1000, len(g)))' \
        "$mode" "$(python3 -c "print(($b-$a)/($t1-$t0))")"
    kill "$pid"
    sleep 1
done

# Wakeups of an idle terminal: every thread's context switches.
client "$term" --standalone >"$out/idle.log" 2>&1 &
pid=$!
sleep 8
switches() { awk '/ctxt_switches/ {s+=$2} END {print s}' /proc/$pid/task/*/status; }
a=$(switches); sleep 10; b=$(switches)
echo "idle wakeups in 10 s: $((b - a))"
kill "$pid"
pass "benchmarks done"
