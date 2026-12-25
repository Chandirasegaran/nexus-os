#!/usr/bin/env bash
# At 125 % a turned page of tiles leaves nothing of the page before behind.
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null || ! command -v pipewire wireplumber pactl >/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock or PipeWire in this image"
    exit 0
fi
source "$root/tools/dev/smoke/shell-quick.bash"

start_comp scaled NEXUS_SCALE=1.25
start_shell
sleep 2
msg action quick-settings >/dev/null
sleep 2
shot one
key Next
sleep 1.5
shot two
# Between the second page's one row of tiles and the dots there is only the
# panel. The first page had three more rows there.
colours=$(convert "$out/two.png" -crop 424x195+825+160 +repage -unique-colors txt:- | tail -n +2 | wc -l)
((colours == 1)) || fail "$colours colours where the panel should be bare"
pass "a turned page of tiles leaves nothing behind at 125 %"
stop_comp
