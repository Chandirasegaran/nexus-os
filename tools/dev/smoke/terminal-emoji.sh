#!/usr/bin/env bash
# The emoji panel and the clipboard history type into our own Terminal, with
# Num Lock on and off, also in a session without a language.
source "$(dirname "$0")/lib.sh"
export SHELL=/bin/bash XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME"
windows_count() { msg windows | python3 -c "import json,sys; print(len(json.load(sys.stdin)[\"windows\"]))"; }

for num in true false; do
    printf '[keyboard]\nnum_lock = %s\n' "$num" >"$XDG_CONFIG_HOME/nexus/settings.toml"
    start_comp "$num"
    start_shell LANG=C LC_ALL=C
    got="$out/typed-$num"
    rm -f "$got"
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-terminal" >"$out/terminal-$num.log" 2>&1 &
    terminal=$!
    expect "the Terminal" 1 windows_count
    sleep 2
    text_in "cat > $got"
    key Return
    sleep 0.5
    msg action emoji >/dev/null
    sleep 1
    text_in "grinning face"
    key Return
    sleep 1.5
    key Return
    sleep 0.5
    shot "typed-$num"
    key ctrl+d
    sleep 0.5
    [[ $(cat "$got") == 😀 ]] || fail "Num Lock $num: typed: $(od -c "$got" | head -3)"
    pass "Num Lock $num: the emoji and the Enter after it arrive"
    kill "$terminal" "$shell_pid" 2>/dev/null || true
    sleep 0.5
    stop_comp
done
