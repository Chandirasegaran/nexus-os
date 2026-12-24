#!/usr/bin/env bash
# The accent changes everything that is ours at once: the ring around the
# window in use, the ground of open programs, the bars.
source "$(dirname "$0")/lib.sh"
conf="$XDG_CONFIG_HOME/nexus/settings.toml"
mkdir -p "$(dirname "$conf")"
look() { printf '[appearance]\ndark = %s\naccent = "%s"\n' "$1" "$2" >"$conf"; }

look true "#F4C430"
start_comp
start_shell
client "${CARGO_TARGET_DIR:-target}/release/nexus-calc" >"$out/calc.log" 2>&1 &
sleep 2.5
many() { # picture colour: how many of its pixels have it
    convert "$out/$1.png" -depth 8 -fill white +opaque "#$2" -fill black -opaque "#$2" \
        -format '%[fx:int((1-mean)*w*h+0.5)]' info:
}
check() { # name dark accent ground
    look "$2" "#$3"
    sleep 1.5
    shot "$1"
    local ring ground
    ring=$(many "$1" "$3") ground=$(many "$1" "$4")
    echo "$1: accent $ring, ground $ground"
    # The start wallpaper holds the yellow itself.
    [[ $1 == pollen ]] || ((ring > 1500)) || fail "$1: the ring is not in the accent"
    ((ground > 20000)) || fail "$1: the window's ground did not follow"
}
check pollen true F4C430 14211C
check sky true 7CC4E8 142026
check rose true F5A3C0 261A1E
check leaf-light false A5D67A FBFCFA
pass "ring, bars and windows follow the accent"
