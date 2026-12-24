#!/usr/bin/env bash
# Every page of Settings, dark and light, wide and narrow, for looking at.
NEXUS_SMOKE_SCREEN=1440x900x24
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
pages=(${NEXUS_SETTINGS_PAGES:-home system devices network personalize accounts time accessibility privacy display colours background power shortcuts about account signin wifi})
if [[ -f "$(dirname "$0")/settings-mocks.bash" ]] && python3 -c 'import dbusmock' 2>/dev/null; then
    source "$(dirname "$0")/settings-mocks.bash"
fi
start_comp a
for width in 1400 900; do
    printf '{"width":%s,"height":820}' "$width" >"$XDG_DATA_HOME/nexus/settings-window.json"
    for theme in dark light; do
        printf '[appearance]\ndark = %s\n' "$([[ $theme == dark ]] && echo true || echo false)" >"$conf"
        start --page "${pages[0]}"
        for p in "${pages[@]}"; do
            env WAYLAND_DISPLAY="$sock" "$settings" --page "$p" >>"$out/settings.log" 2>&1
            is "page $p" "$p" 'a["page"]'
            sleep 1
            shot "$p-$theme-$width"
        done
        quit
    done
done
! grep -q panicked "$out/settings.log" || fail "a panic was logged"
stop_comp
pass "pictures of ${#pages[@]} pages"
