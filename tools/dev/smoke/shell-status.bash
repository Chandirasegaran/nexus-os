# What shell-status.sh and shell-looks.sh share. Sourced after shell-quick.bash.
# shellcheck shell=bash
frames() { stat_of frames; }
away_from_minute() { local s=$((10#$(date +%S))); ((s < 60 - $1 - 1)) || sleep $((61 - s)); }
idle_frames() {
    away_from_minute "$1"
    local a b
    a=$(frames)
    sleep "$1"
    b=$(frames)
    # No number is no proof of nothing drawn.
    [[ $a =~ ^[0-9]+$ && $b =~ ^[0-9]+$ ]] || { echo 9999; return; }
    echo $((b - a))
}
notices() { grep -c 'nexus-shell: notice:' "$out/shell.log" || true; }
last_notice() { grep 'nexus-shell: notice:' "$out/shell.log" | tail -1 | sed 's/.*notice: //'; }
gone_count() { grep -c 'notice gone' "$out/shell.log" || true; }
wait_gone() { wait_for "$out/shell.log" 'notice gone' $(($1 + 1)); sleep 0.3; }
# Three pictures of a notice: coming, there, leaving. Then nothing is drawn.
pictures() { # name, seconds it stays
    sleep 0.04
    shot "osd-$1-start"
    sleep 0.6
    shot "osd-$1-middle"
    sleep "$(awk -v s="$2" 'BEGIN { print s - 0.6 }')"
    shot "osd-$1-end"
}
notice_of() { # name, stays, words wanted, command...
    local what="$1" stays="$2" words="$3" before
    shift 3
    before=$(gone_count)
    "$@" >/dev/null 2>&1
    pictures "$what" "$stays"
    [[ $(last_notice) == $words ]] || fail "$what: the notice said '$(last_notice)', wanted '$words'"
    wait_gone "$before"
}
press() { xdotool key "$1"; }
setting() { python3 -c 'import tomllib,sys
t = tomllib.load(open(sys.argv[1], "rb"))
for k in sys.argv[2].split("."): t = t.get(k, {})
print(" ".join(e["name"] + ("" if e.get("wide", True) else "/small") for e in t) if isinstance(t, list) else (t if t != {} else ""))' "$XDG_CONFIG_HOME/nexus/settings.toml" "$1" 2>/dev/null; }
tiles() { setting quick_settings.tiles; }
open_panel() { msg action quick-settings >/dev/null; sleep 1.2; }
close_panel() { msg action quick-settings >/dev/null; sleep 0.8; }

# (A null source cannot be muted here, so the notice's words are what count.)
