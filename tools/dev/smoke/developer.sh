#!/usr/bin/env bash
# Settings > About > Developer: the list from a pretend server, without a
# network, trying again, and where the links go.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
export XDG_CACHE_HOME=$HOME/.cache
mkdir -p "$XDG_RUNTIME_DIR/bin" "$XDG_RUNTIME_DIR/web"
printf '#!/bin/sh\necho "$1" >>"%s/opened.log"\n' "$out" >"$XDG_RUNTIME_DIR/bin/xdg-open"
chmod +x "$XDG_RUNTIME_DIR/bin/xdg-open"
export PATH="$XDG_RUNTIME_DIR/bin:$PATH"
cat >"$XDG_RUNTIME_DIR/web/list" <<'JSON'
[{"login":"Chandirasegaran","contributions":373,"type":"User","html_url":"https://wrong.example/"},
 {"login":"helper-two","contributions":1,"type":"User"},
 {"login":"robot","contributions":5,"type":"Bot"}]
JSON
port=18737
export NEXUS_CONTRIBUTORS_URL=http://127.0.0.1:$port/list
serve() {
    python3 -m http.server "$port" --bind 127.0.0.1 -d "$XDG_RUNTIME_DIR/web" >"$out/web.log" 2>&1 &
    web=$!
    for _ in $(seq 50); do curl -s "$NEXUS_CONTRIBUTORS_URL" >/dev/null && break; sleep 0.1; done
}
ids() { st "' '.join(x for x in r if x.startswith(('person:','contributors')))"; }
# press ROW: with the keyboard, which needs no place on the screen.
press() {
    go developer "$1"
    key Return
}
opened() { tail -n 1 "$out/opened.log" 2>/dev/null; }

start_comp a

# No network and nothing kept.
start --page about
go about developer
key Return
is "About leads to Developer" developer 'a["page"]'
expect "offline" "contributors-retry contributors-none" ids
shot offline
[[ ! -s $out/opened.log ]] || fail "something was opened by itself"

# (Going to a row opens the page again, which would ask by itself.)
go developer contributors-retry
serve
key Return
expect "try again" "person:Chandirasegaran person:helper-two" ids
value "the count" "373 commits" person:Chandirasegaran
pass "offline says so, trying again gets the list without its bot"

for link in "developer-card https://github.com/Chandirasegaran" \
    "source https://github.com/Chandirasegaran/nexus-os" \
    "website https://nexusos.chandirasegaran.dpdns.org" \
    "person:helper-two https://github.com/helper-two"; do
    read -r row url <<<"$link"
    press "$row"
    expect "$row opens its address" "$url" opened
done
pass "the links go to the right addresses"

# Kept: no server is asked within a day.
quit
kill "$web"
wait "$web" 2>/dev/null || true
: >"$out/web.log"
start --page developer
expect "the kept list" "person:Chandirasegaran person:helper-two" ids
pass "the kept list is shown without asking"
quit

# A day later, without a network: the kept list and the line.
sed -i 's/"at":[0-9]*/"at":1000/' "$XDG_CACHE_HOME/nexus/contributors.json"
start --page developer
expect "an old list, offline" "contributors-retry person:Chandirasegaran person:helper-two" ids
pass "an old list is shown when asking fails"
quit
stop_comp

for scale in 1 1.25; do
    for theme in dark light; do
        printf '[appearance]\ndark = %s\n' "$([[ $theme == dark ]] && echo true || echo false)" >"$conf"
        sed -i "s/\"at\":[0-9]*/\"at\":$(date +%s)/" "$XDG_CACHE_HOME/nexus/contributors.json"
        start_comp "$theme-$scale" NEXUS_SCALE=$scale
        start --page developer
        key super+Up
        sleep 1
        shot "$theme-$scale"
        quit
        stop_comp
    done
done
! grep -q panicked "$out/settings.log" || fail "a panic was logged"
pass "pictures, dark and light, at 100 and 125 %"
