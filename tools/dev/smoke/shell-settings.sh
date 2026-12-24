#!/usr/bin/env bash
# Settings are followed while running, a bad file is survived, and idle.
source "$(dirname "$0")/lib.sh"
settings() {
    mkdir -p "$XDG_CONFIG_HOME/nexus"
    printf '%b' "$1" >"$XDG_CONFIG_HOME/nexus/settings.toml"
}

start_comp
start_shell
msg action search-centre >/dev/null
see 700 160 14211C "a new system starts dark"
key Escape
settings '[appearance]\ndark = false\n'
sleep 1
msg action search-centre >/dev/null
see 700 160 FBFCFA "light search"
shot light-search
key Escape
settings '[appearance]\ndark = true\n'
sleep 1
msg action search-centre >/dev/null
sleep 0.8
shot dark-search
[[ $(colour dark-search 700 160) != FBFCFA ]] || fail "dark mode was not followed"
key Escape
for panel in start clipboard-history emoji quick-settings notifications snap-layouts widgets; do
    msg action "$panel" >/dev/null
    sleep 0.8
    shot "dark-$panel"
    key Escape
done
pass "dark mode applies live"

settings '[appearance]\ndark = false\n[taskbar]\nalign = "left"\nsize = "large"\nlabels = true\n'
see 640 732 153A30 "large bar"
shot left
pass "task bar size, alignment and labels apply live"
settings '[appearance]\ndark = false\n[taskbar]\nauto_hide = true\n'
move 640 300
sleep 1
gone 640 745 153A30 "auto-hide"
move 640 799
see 640 745 153A30 "the bar comes back at the edge"
move 640 300
gone 640 745 153A30 "and hides again"
pass "auto-hide"
settings '[appearance]\ndark = false\n[wallpaper]\npicture = "delta"\n'
sleep 1.5
shot delta
settings '[appearance\nbroken'
sleep 1.5
shot broken-file
see 2 797 0B1915 "dark defaults after a bad file"
kill -0 "$shell_pid" || fail "shell died on a bad file"
pass "a bad settings file is survived"

settings ''
sleep 2
move 640 300
sleep 2
echo "   PSS nexus-shell after using it: $(pss "$shell_pid") MB"
before=$(stat_of frames)
cpu() { awk '{print $14 + $15}' "/proc/$shell_pid/stat"; }
c0=$(cpu)
sleep 5
frames=$(($(stat_of frames) - before))
echo "   idle 5 s: $frames frames, shell CPU ticks $(($(cpu) - c0))"
((frames <= 1)) || fail "something redraws while idle"
pass "idle draws nothing"
stop_comp
