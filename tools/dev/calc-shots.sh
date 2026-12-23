# Pictures of every mode, dark and light, for looking at:
#   tools/dev/run.sh bash tools/dev/calc-shots.sh [folder]
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/smoke/lib.sh"
pics=${1:-$out}
export LANG=en_IN.UTF-8 LC_ALL=C.UTF-8 NEXUS_CALCULATOR_DEBUG=$XDG_RUNTIME_DIR/calc.sock
unset LC_ALL
mkdir -p "$XDG_CONFIG_HOME/nexus"
start_comp a
run() { xdotool type --delay 30 -- "$1"; sleep 0.2; }
take() { sleep 0.5; import -window root "$pics/$1.png"; }
for theme in dark light; do
    printf '[appearance]\ndark = %s\n' "$([[ $theme == dark ]] && echo true || echo false)" >"$XDG_CONFIG_HOME/nexus/settings.toml"
    rm -rf "$HOME/.local"
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-calc" --standalone >"$out/calc.log" 2>&1 &
    app=$!
    sleep 1.5
    run '1250*4'; key Return; run '18% of 2500'; key Return; run '100000+25.5*3'; take "$theme-1-standard"
    key ctrl+2; key Escape; run 'sin(30)+sqrt(2)^2+5!'; take "$theme-2-scientific"
    key ctrl+3; key Escape; run '48879 xor 255'; take "$theme-3-programmer"
    key ctrl+4; key Escape; run '12.5'; take "$theme-4-convert"
    key ctrl+5; take "$theme-5-date"
    cat "$out/calc.log"
    kill $app; wait $app 2>/dev/null || true
done
stop_comp
