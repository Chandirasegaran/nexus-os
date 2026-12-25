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

# From the wallpaper: it follows each new picture; a grey one changes nothing;
# switched off, the accent stays.
convert -size 1280x800 gradient:'#0E2A4A'-'#3C7FB8' "$out/sea.png"
convert -size 1280x800 gradient:'#5A1410'-'#C8452F' "$out/brick.png"
convert -size 1280x800 gradient:'#202020'-'#C0C0C0' "$out/stone.png"
paper() { printf '[appearance]\ndark = true\naccent = "%s"\naccent_auto = %s\n[wallpaper]\npicture = "%s"\n' "$1" "$2" "$out/$3.png" >"$conf"; }
accent() { sed -n 's/^accent = "#\(..\)\(..\)\(..\)"/\1 \2 \3/p' "$conf"; }
most() { local r g b; read -r r g b < <(accent); r=$((16#$r)) g=$((16#$g)) b=$((16#$b))
    if ((b > r && b > g)); then echo blue; elif ((r > g && r > b)); then echo red; else echo "other $r $g $b"; fi; }
paper "#F4C430" true sea
expect "blue from the sea" blue most
sleep 0.6; shot from-sea
blue=$(accent)
sed -i "s|sea.png|stone.png|" "$conf"; sleep 1.5
[[ $(accent) == "$blue" ]] || fail "a grey picture changed the accent: $(accent)"
sed -i "s|stone.png|brick.png|" "$conf"
expect "red from the bricks" red most
sleep 0.6; shot from-brick
paper "#7CC4E8" false brick; sleep 1.5
[[ $(accent) == "7C C4 E8" ]] || fail "it follows although switched off: $(accent)"
pass "the accent follows the wallpaper when that is wanted"
