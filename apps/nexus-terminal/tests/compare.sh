#!/usr/bin/env bash
# The same text in our terminal and in Ptyxis, same font and size, for a
# side-by-side picture. Run through tests/run.sh.
. /src/tools/dev/smoke/lib.sh
apps=/src/apps/nexus-terminal
mkdir -p "$HOME/.local/share/fonts"
cp /src/assets/fonts/*/*.ttf "$HOME/.local/share/fonts/"
fc-cache -f >/dev/null
export ZDOTDIR=$HOME
printf 'PROMPT="%%~ %%# "\n' >"$HOME/.zshrc"
export GSETTINGS_BACKEND=keyfile GSK_RENDERER=cairo
mkdir -p "$XDG_CONFIG_HOME/glib-2.0/settings"
cat >"$XDG_CONFIG_HOME/glib-2.0/settings/keyfile" <<'K'
[org/gnome/Ptyxis]
use-system-font=false
font-name='Spline Sans Mono 12'
interface-style='light'
K
start_comp
grab() { # name: a picture of the newest window only
    local r; r=$(msg windows | python3 -c 'import json,sys; w=json.load(sys.stdin)["windows"][-1]["rect"]; print("%dx%d+%d+%d"%(w["w"],w["h"],w["x"],w["y"]))')
    shot "$1-full"
    convert "$out/$1-full.png" -crop "$r" +repage "$out/$1.png"
}
client "$bin/nexus-terminal" --standalone -e sh -c "sh $apps/tests/demo.sh; sleep 60" >"$out/ours.log" 2>&1 &
ours=$!
wait_for "$log" 'window opened id=1 '
sleep 2
grab ours
kill $ours; sleep 1
# Ptyxis starts programs through systemd-run, and the container has no systemd.
mkdir -p "$HOME/shim"
cat >"$HOME/shim/systemd-run" <<'S'
#!/bin/sh
while [ $# -gt 0 ]; do case "$1" in --) shift; break ;; -*) shift ;; *) break ;; esac; done
exec "$@"
S
chmod +x "$HOME/shim/systemd-run"
export PATH="$HOME/shim:$PATH"
client dbus-run-session -- ptyxis -s -- sh -c "sh $apps/tests/demo.sh; sleep 60" >"$out/ptyxis.log" 2>&1 &
wait_for "$log" 'window opened id=2 '
sleep 4
grab ptyxis
convert "$out/ours.png" "$out/ptyxis.png" -background '#777' +append "$out/side-by-side.png"
pass "side by side at $out/side-by-side.png"
