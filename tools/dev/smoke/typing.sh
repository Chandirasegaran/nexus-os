#!/usr/bin/env bash
# Typing at once after opening Start or search gives exactly what was typed:
# no letter twice, none lost.
source "$(dirname "$0")/lib.sh"

start_comp
start_shell
# last PREFIX: what the field holds, as the panel last searched it.
last() { sed -n "s/^$1 \"\([^\"]*\)\".*/\1/p" "$out/shell.log" | tail -n 1; }
try() { # action prefix
    for i in $(seq 20); do
        : >"$out/shell.log"
        msg action "$1" >/dev/null
        sleep "0.$(printf '%03d' $((i % 10 * 25)))"
        xdotool type --delay $((5 + i % 4 * 15)) "test"
        expect "$1, try $i" test last "$2"
        sleep 0.3
        [[ $(last "$2") == test ]] || fail "$1, try $i changed afterwards: $(last "$2")"
        key Escape
        key Escape
        sleep 0.4
    done
    pass "$1: 'test' twenty times, as typed"
}
try start start
try search find
try search-centre search
kill -0 "$shell_pid" || fail "the shell died"
stop_comp
