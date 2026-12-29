# Updates end to end, as root with real dpkg and apt: a key made here, an index
# made by tools/deb/repo.sh and served here over HTTP. Found, refused (wrong
# signature, old index, other names), offline, disk full, installed, history,
# undo, the page and the notices. Only in a container.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv ]] || exit 2
[[ $(id -u) == 0 ]] || { echo "SKIP [$name]: not root"; exit 0; }
if ! command -v gpg >/dev/null || ! command -v gpg-agent >/dev/null || ! command -v dpkg-repack >/dev/null; then
    { apt-get update -qq && apt-get install -y -qq --no-install-recommends gpg gpg-agent dpkg-repack; } >/dev/null 2>&1 ||
        { echo "SKIP [$name]: gpg or dpkg-repack is not in this image and there is no network"; exit 0; }
fi
appd="$bin/nexus-appd"
work="$XDG_RUNTIME_DIR/work"
srv="$work/srv"
mkdir -p "$work" "$srv/apt"
chmod 755 "$work" "$srv" "$srv/apt" "$XDG_RUNTIME_DIR"
export GNUPGHOME="$work/keys"
mkdir -m 700 "$GNUPGHOME"

# Only our source, whatever the image has.
aside="$work/sources"
mkdir -p "$aside"
mv /etc/apt/sources.list.d/* /etc/apt/sources.list "$aside/" 2>/dev/null || true
restore() {
    kill $(jobs -p) 2>/dev/null || true
    rm -f /etc/apt/sources.list.d/nexusos.sources /etc/apt/preferences.d/nexusos
    cp -a "$aside"/*.sources "$aside"/*.list /etc/apt/sources.list.d/ 2>/dev/null || true
    rm -f /etc/apt/sources.list.d/nx-debian.list
    dpkg --purge nexusos intruder nx-sec >/dev/null 2>&1 || true
    rm -rf /var/lib/nexus /dev/shm/archives /dev/shm/filler
}
trap restore EXIT

gpg --batch --passphrase '' --quick-gen-key 'Thrown away <a@invalid>' ed25519 sign never 2>/dev/null
gpg --batch --passphrase '' --quick-gen-key 'Somebody else <b@invalid>' ed25519 sign never 2>/dev/null
install -d /usr/share/keyrings /usr/share/nexusos/apt
gpg --export a@invalid >/usr/share/keyrings/nexusos-archive-keyring.gpg
cp "$root/distro/overlay/etc/apt/sources.list.d/nexusos.sources" /etc/apt/sources.list.d/
cp "$root/distro/overlay/etc/apt/preferences.d/nexusos" /etc/apt/preferences.d/
port=$((8700 + RANDOM % 200))
printf 'http://127.0.0.1:%s/apt\tpriority:1\n' "$port" >/usr/share/nexusos/apt/mirrors.list
serve() {
    python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$srv" >"$out/http.log" 2>&1 &
    http=$!
    for _ in $(seq 50); do (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null && return 0; sleep 0.1; done
    fail "no web server"
}
serve

# Packages: NexusOS and one that is not ours, each a small one with a version.
deb() { # name version [size in MB]
    local d="$work/build/$1-$2"
    mkdir -p "$d/DEBIAN" "$d/usr/share/$1" "$work/debs/$2"
    echo "$2" >"$d/usr/share/$1/version"
    [[ -z ${3:-} ]] || head -c "${3}M" /dev/urandom >"$d/usr/share/$1/big"
    printf 'Package: %s\nVersion: %s\nArchitecture: all\nMaintainer: t <t@invalid>\nDescription: test\n' "$1" "$2" >"$d/DEBIAN/control"
    dpkg-deb --root-owner-group -Znone -b "$d" "$work/debs/$2/$1-$2.deb" >/dev/null
}
printf '# NexusOS 0.1.2\nA test of updates.\n## New\n- Something new.\n## Fixed\n- Something fixed.\n' >"$work/news.md"
publish() { # repo.sh options...
    bash "$root/tools/deb/repo.sh" --out "$work/index" --key a@invalid "$@" >"$out/repo.log" 2>&1 || fail "repo.sh: $(cat "$out/repo.log")"
    rm -rf "$srv/apt/apt-index"
    cp -r "$work/index/index/apt-index" "$srv/apt/"
    if [[ -d $work/index/packages ]]; then
        cp -r "$work/index/packages/." "$srv/apt/"
    fi
    # Served by date: a new index must not look older than the one before.
    sleep 1.1
}
again() { publish --from "$work/index/index/apt-index" "$@"; }

deb nexusos 0.1.1
deb intruder 1.0
dpkg -i "$work/debs/0.1.1/"*.deb "$work/debs/1.0/"*.deb >/dev/null
rm -rf /var/lib/nexus

a() { "$appd" "$@" >"$work/log" 2>&1 || { echo "--- $*"; cat "$work/log"; return 1; }; }
ours() { python3 -c 'import json;v=json.load(open("/var/lib/nexus/apps/check.json"))["ours"];print(v if isinstance(v,str) else next(iter(v)))'; }
offered() { "$appd" offer | python3 -c 'import json,sys;o=json.load(sys.stdin);print(o["system"]["version"] if o["system"] else "none", len(o["others"]))'; }
version() { dpkg-query -W -f='${Version}' nexusos; }

# 1. Not published yet: silence, and no error.
a check || fail "check with no index"
[[ $(ours) == Unpublished && $(offered) == "none 0" ]] || fail "404: $(ours), $(offered)"
pass "no index yet: nothing offered, no error"

# 2. Found, with the notes; other names from our source are ignored.
deb nexusos 0.1.2 30
deb intruder 2.0
mkdir -p "$work/release"
cp "$work/debs/0.1.2/nexusos-0.1.2.deb" "$work/debs/2.0/intruder-2.0.deb" "$work/release/"
publish --news "$work/news.md" "$work/release"
a check || fail "check"
[[ $(ours) == Fine ]] || fail "after publishing: $(ours); $(cat "$work/log")"
[[ $(offered) == "0.1.2 0" ]] || fail "offered: $(offered)"
grep -q 'Something new' /var/lib/nexus/apps/news.md || fail "the notes did not come"
pass "update found, notes fetched and checked, a foreign package from our source ignored"

# apt itself has nothing to say about either list, read as the shipped source
# reads it (docs/upgrades.md: "Conflicting distribution").
bash "$root/tools/deb/repo.sh" --out "$work/index" --key a@invalid --channel test "$work/release" >"$out/repo.log" 2>&1 ||
    fail "repo.sh: $(cat "$out/repo.log")"
cp -r "$work/index/index/apt-index-test" "$srv/apt/"
for suite in apt-index apt-index-test; do
    sed "s|^Suites:.*|Suites: $suite/|" "$root/distro/overlay/etc/apt/sources.list.d/nexusos.sources" >"$work/one.sources"
    rm -rf "$work/lists" && mkdir -p "$work/lists/partial"
    apt-get -o Dir::Etc::SourceList="$work/one.sources" -o Dir::Etc::SourceParts=- -o Dir::State::Lists="$work/lists" \
        -o APT::Sandbox::User=root update >"$out/apt-$suite.log" 2>&1 || fail "apt on $suite: $(cat "$out/apt-$suite.log")"
    grep -q "$suite/ InRelease" "$out/apt-$suite.log" || fail "apt did not read $suite"
    ! grep -qE '^(W|E|N|Warning|Error|Notice):' "$out/apt-$suite.log" || fail "apt on $suite: $(cat "$out/apt-$suite.log")"
done
pass "apt has nothing to say about apt-index and apt-index-test"

# 3. Notes that do not have the signed hash are not taken.
echo "evil" >>"$srv/apt/apt-index/news.md"
rm /var/lib/nexus/apps/news.md
a check || fail "check with changed notes"
[[ ! -e /var/lib/nexus/apps/news.md ]] || fail "changed notes were taken"
again
a check
pass "notes changed on the server are refused"

# 4. A wrong signature, somebody else's key, an old index: nothing changes.
sed -i 's/^Label: NexusOS/Label: Nexus0S/' "$srv/apt/apt-index/InRelease"
a check || true
[[ $(ours) == BadSignature ]] || fail "changed index: $(ours)"
bash "$root/tools/deb/repo.sh" --out "$work/other" --key b@invalid "$work/release" >/dev/null 2>&1
rm -rf "$srv/apt/apt-index" && cp -r "$work/other/index/apt-index" "$srv/apt/"
rm -rf /var/lib/apt/lists/*apt-index*
a check || true
[[ $(ours) == BadSignature && $(offered) == "none 0" ]] || fail "other key: $(ours), $(offered)"
pass "a changed index and one signed by another key are refused"
again --valid-days -1
rm -rf /var/lib/apt/lists/*apt-index*
a check || true
[[ $(ours) == Expired && $(offered) == "none 0" ]] || fail "expired: $(ours), $(offered)"
pass "an expired index is refused"
again

# 5. No network: said as that.
kill "$http" && wait "$http" 2>/dev/null || true
a check || true
[[ $(ours) == Offline ]] || fail "no network: $(ours)"
serve
a check
pass "no network is said, and the next check is fine"

# The second address alone is enough: with our server gone, and with one that
# has the index and not the packages, as the real one. On another host: apt
# gives up on a whole host at once.
second=$((port + 300))
mkdir -p "$work/srv2"
cp -r "$srv/apt" "$work/srv2/"
python3 -I -m http.server "$second" --bind 127.0.0.2 --directory "$work/srv2" >"$out/http2.log" 2>&1 &
other=$!
# On a busy computer it takes a moment to listen.
for _ in $(seq 100); do (: </dev/tcp/127.0.0.2/"$second") 2>/dev/null && break; sleep 0.1; done
printf 'http://127.0.0.1:%s/apt\tpriority:1\nhttp://127.0.0.2:%s/apt\tpriority:2\n' "$port" "$second" >/usr/share/nexusos/apt/mirrors.list
mv "$srv/apt/v0.1.2" "$work/away"
apt-get clean
a download || fail "a package the first address does not have"
grep -q 'GET /apt/v0.1.2/.* 200' "$out/http2.log" || fail "it did not come from the second address"
kill "$http" && wait "$http" 2>/dev/null || true
apt-get clean
rm -rf /var/lib/apt/lists/*apt-index*
a check
[[ $(ours) == Fine && $(offered) == "0.1.2 0" ]] || fail "first address gone: $(ours), $(offered)"
a download || fail "no download with the first address gone"
pass "index and package come from the second address when the first lacks them"
kill "$other"
apt-get clean
mv "$work/away" "$srv/apt/v0.1.2"
printf 'http://127.0.0.1:%s/apt\tpriority:1\n' "$port" >/usr/share/nexusos/apt/mirrors.list
serve
a check

# 6. Slow start and stop.
again --version 0.1.2 --phase 0
a check
[[ $(offered) == "none 0" ]] || fail "a stopped version was offered"
again --version 0.1.2 --phase 100
a check
[[ $(offered) == "0.1.2 0" ]] || fail "promoted again: $(offered)"
pass "stopped is not offered; promoted again is"

# 7. Disk full: refused before anything starts.
mv /var/cache/apt/archives /var/cache/apt/archives.real
mkdir -p /dev/shm/archives/partial
ln -s /dev/shm/archives /var/cache/apt/archives
free_mb=$(df --output=avail -BM /dev/shm | tail -1 | tr -dc 0-9)
head -c "$((free_mb - 8))M" /dev/zero >/dev/shm/filler
"$appd" run '{"Update":[]}' >"$work/log" 2>&1 && fail "installed with a full disk"
grep -q "not enough free space" "$work/log" || fail "disk full: $(cat "$work/log")"
[[ $(version) == 0.1.1 && -z $(dpkg --audit) ]] || fail "something changed"
rm -f /var/cache/apt/archives /dev/shm/filler
rm -rf /dev/shm/archives
mv /var/cache/apt/archives.real /var/cache/apt/archives
pass "a full disk is refused and nothing changes"

# 8. Download ahead, install without a network, history, undo.
a download || fail "download"
[[ $(version) == 0.1.1 ]] || fail "download installed it"
a run '{"Update":[]}' || fail "install"
[[ $(version) == 0.1.2 && $(dpkg-query -W -f='${Version}' intruder) == 1.0 ]] || fail "after: $(version)"
"$bin/nexus-appd" status | grep -q '"restart_needed":true' || fail "no restart asked"
grep -q 'Upgrade: nexusos' /var/log/apt/history.log || fail "no history"
pass "downloaded ahead, installed, in apt's log, restart asked"
a undo || fail "undo"
[[ $(version) == 0.1.1 ]] || fail "undo left $(version)"
pass "undo goes back to 0.1.1"

# 9. Choices: what may be written, and nothing else.
a choices '{"auto_fixes":false,"channel":"Test"}' || fail "choices"
grep -q '^Suites: apt-index-test/' /etc/apt/sources.list.d/nexusos.sources || fail "channel not written"
grep -q '"auto_fixes":false' /var/lib/nexus/apps/choices.json || fail "the switch not written"
a choices '{"url":"http://evil"}' >/dev/null && fail "an address was taken"
a choices '{"channel":"Stable"}' || fail "back"
pass "the switches are written by root; unknown fields are refused"

# --- The page and the notices, through the bus, as the desktop does it. ---
# As after a restart, or "Restart to finish" is said first.
rm -f /run/nexus-apps-restart /run/reboot-required
a check
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system-bus"
dbus-daemon --session --address="$DBUS_SYSTEM_BUS_ADDRESS" --nofork --nopidfile >"$out/system-bus.log" 2>&1 &
for _ in $(seq 50); do [[ -S $XDG_RUNTIME_DIR/system-bus ]] && break; sleep 0.1; done
python3 -m dbusmock --system --template polkitd >"$out/polkit.log" 2>&1 &
for _ in $(seq 50); do
    gdbus call --system -d org.freedesktop.PolicyKit1 -o /org/freedesktop/PolicyKit1/Authority \
        -m org.freedesktop.DBus.Mock.AllowUnknown true >/dev/null 2>&1 && break
    sleep 0.1
done
"$appd" >"$out/appd.log" 2>&1 &
appd_pid=$!

source "$(dirname "$0")/settings.bash"
printf '[appearance]\ndark = true\n' >"$conf"
start_comp a
start_shell NEXUS_SESSION_DRYRUN=1
export PATH="$bin:$PATH"
rm -f /var/lib/nexusos/updated-from

# The notice of a new version, drawn by the real desktop.
env WAYLAND_DISPLAY="$sock" NEXUS_UPDATE_SETTLE=0 "$bin/nexus-update" notify >"$out/notify.log" 2>&1 &
notify=$!
for _ in $(seq 100); do [[ -e $XDG_RUNTIME_DIR/nexus-update ]] && break; sleep 0.1; done
[[ -e $XDG_RUNTIME_DIR/nexus-update ]] || fail "no update was told to the desktop: $(cat "$out/notify.log")"
sleep 1.5
shot notice
grep -q '"version":"0.1.2"' "$HOME/.local/state/nexus/update-said.json" || fail "not said: $(cat "$out/notify.log")"
pass "the notice of a new version"
# The same version is not said again at once.
kill "$notify" 2>/dev/null || true
env WAYLAND_DISPLAY="$sock" NEXUS_UPDATE_SETTLE=0 timeout 30 "$bin/nexus-update" notify >"$out/notify2.log" 2>&1 || fail "the second look did not end"
[[ $(python3 -c 'import json;print(len(json.load(open("'"$HOME"'/.local/state/nexus/update-said.json"))["times"]))') == 1 ]] || fail "said twice"
pass "said once, not again at once"

# The page.
start --page update
sleep 3
shot page
is "the Update page" update 'a["page"]'
is "says there are updates" "Updates available" '[x["name"] for x in a["rows"] if x["id"]=="state"][0]'
is "offers 0.1.2" "NexusOS 0.1.2" '[x["name"] for x in a["rows"] if x["id"]=="card"][0]'
is "with its notes" true '"news" in r and any(i.startswith("point:") for i in r)'
is "options and history" true '{"auto","ask","pause","update-metered","from","to","channel"} <= set(r)'
value "nothing installs by itself until asked" off auto
at news
is "what's new opens" true 'any(i.startswith("all:") for i in r)'
sleep 0.5
shot page-news
# "Install now" stands left of "Tonight", which is where `at` clicks.
read -r x y < <(st "'%d %d' % (r['card']['x'] - 118, r['card']['y'])")
click_in "$x" "$y"
sleep 4
is "installed by the button" 0.1.2 '"'"$(version)"'"'
[[ $(version) == 0.1.2 ]] || fail "Install now did nothing: $(version)"
is "restart to finish" "Restart to finish" '[x["name"] for x in a["rows"] if x["id"]=="state"][0]'
shot page-restart
pass "the page: state, notes, Install now, Restart to finish"

# Debian's security fixes, with the switch off: marked in the notice and on the
# page. An index that names itself as the security archive does.
quit
deb nx-sec 1.0
dpkg -i "$work/debs/1.0/nx-sec-1.0.deb" >/dev/null
deb nx-sec 1.1
mkdir -p "$srv/debian"
cp "$work/debs/1.1/nx-sec-1.1.deb" "$srv/debian/"
(cd "$srv/debian" && {
    dpkg-deb -f nx-sec-1.1.deb
    printf 'Filename: ./nx-sec-1.1.deb\nSize: %s\nSHA256: %s\n' "$(stat -c %s nx-sec-1.1.deb)" "$(sha256sum nx-sec-1.1.deb | cut -d' ' -f1)"
} >Packages && {
    printf 'Origin: Debian\nLabel: Debian-Security\nSuite: stable-security\nCodename: trixie-security\nSHA256:\n'
    printf ' %s %s Packages\n' "$(sha256sum Packages | cut -d' ' -f1)" "$(stat -c %s Packages)"
} >Release)
echo "deb [trusted=yes] http://127.0.0.1:$port/debian ./" >/etc/apt/sources.list.d/nx-debian.list
apt-get update >"$out/apt-debian.log" 2>&1 || fail "apt on the pretend security archive"
rm -f /run/nexus-apps-restart /run/reboot-required
said() { python3 -c 'import json,sys;print(json.load(open(sys.argv[1])).get("fixes_at",0) > 0)' "$HOME/.local/state/nexus/update-said.json"; }
env WAYLAND_DISPLAY="$sock" NEXUS_UPDATE_SETTLE=0 "$bin/nexus-update" notify >"$out/notify3.log" 2>&1 &
notify=$!
expect "the security notice" True said
sleep 1.5
shot notice-security
kill "$notify" 2>/dev/null || true
pass "waiting security fixes are told, with the switch off"
start --page update
sleep 3
is "marked on top" "Security updates available" '[x["name"] for x in a["rows"] if x["id"]=="state"][0]'
at others
is "and in the list" true 'str(r["pkg:nx-sec"].get("value","")).startswith("Security: ")'
sleep 0.5
shot page-security
pass "the page marks security fixes"
[[ $(dpkg-query -W -f='${Version}' nx-sec) == 1.0 ]] || fail "it installed by itself"
kill "$appd_pid" 2>/dev/null || true
alive "after all"
stop_comp
