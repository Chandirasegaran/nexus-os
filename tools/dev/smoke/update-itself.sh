# What installs by itself, as root with real dpkg and apt: repositories made
# here that say they are Debian's security archive, Debian's ordinary one and
# ours, served over HTTP. Switched off nothing changes; switched on only what
# the switch covers, with an undo. Only in a container.
# accounts
# shellcheck shell=bash
[[ -f /.dockerenv ]] || exit 2
set -euo pipefail
name=update-itself
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
appd="${APPD:-${CARGO_TARGET_DIR:-$root/target}/release/nexus-appd}"
[[ $(id -u) == 0 ]] || { echo "SKIP [$name]: not root"; exit 0; }
if ! command -v dpkg-repack >/dev/null; then
    { apt-get update -qq && apt-get install -y -qq --no-install-recommends dpkg-repack; } >/dev/null 2>&1 ||
        { echo "SKIP [$name]: dpkg-repack is not in this image and there is no network"; exit 0; }
fi
work=$(mktemp -d)
chmod 755 "$work"
fail() { echo "FAIL [$name]: $*"; tail -n 15 "$work/log" 2>/dev/null || true; exit 1; }
pass() { echo "PASS [$name]: $*"; }

# Only the sources made here, whatever the image has.
aside="$work/sources"
mkdir -p "$aside"
mv /etc/apt/sources.list.d/* /etc/apt/sources.list "$aside/" 2>/dev/null || true
packages=(nx-sec nx-both nx-plain nx-more nx-newlib nx-held nx-big nexusos)
restore() {
    kill $(jobs -p) 2>/dev/null || true
    rm -f /etc/apt/sources.list.d/nx-*.list
    cp -a "$aside"/*.sources "$aside"/*.list /etc/apt/sources.list.d/ 2>/dev/null || true
    apt-mark unhold nx-held >/dev/null 2>&1 || true
    dpkg --purge --force-depends "${packages[@]}" >/dev/null 2>&1 || true
    rm -rf /var/lib/nexus/apps /boot/nexus-undo-available
}
trap restore EXIT

srv="$work/srv"
mkdir -p "$srv"/{security,debian,ours} "$work/first"
port=$((8900 + RANDOM % 200))
python3 -I -m http.server "$port" --bind 127.0.0.1 --directory "$srv" >"$work/http.log" 2>&1 &
for _ in $(seq 100); do (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null && break; sleep 0.1; done

deb() { # folder name version [control line]
    local d="$work/build/$2-$3"
    mkdir -p "$d/DEBIAN" "$d/usr/share/$2"
    echo "$3" >"$d/usr/share/$2/version"
    printf 'Package: %s\nVersion: %s\nArchitecture: all\nMaintainer: t <t@invalid>\nDescription: test\n' "$2" "$3" >"$d/DEBIAN/control"
    [[ -z ${4:-} ]] || echo "$4" >>"$d/DEBIAN/control"
    dpkg-deb --root-owner-group -b "$d" "$1/$2_$3_all.deb" >/dev/null
}
# An index that names itself as the archive does.
index() { # folder origin label suite
    (cd "$srv/$1" && for f in *.deb; do
        dpkg-deb -f "$f"
        printf 'Filename: ./%s\nSize: %s\nSHA256: %s\n\n' "$f" "$(stat -c %s "$f")" "$(sha256sum "$f" | cut -d' ' -f1)"
    done >Packages
    {
        printf 'Origin: %s\nLabel: %s\nSuite: %s\nCodename: %s\nDate: %s\nSHA256:\n' "$2" "$3" "$4" "$4" "$(date -Ru)"
        printf ' %s %s Packages\n' "$(sha256sum Packages | cut -d' ' -f1)" "$(stat -c %s Packages)"
    } >Release)
}
indexes() {
    index security Debian Debian-Security stable-security
    index debian Debian Debian stable
    index ours NexusOS NexusOS apt-index
    # Served by date: a new index must not look older than the one before.
    sleep 1.1
    "$appd" refresh >"$work/log" 2>&1 || fail "refresh"
}
a() { "$appd" "$@" >"$work/log" 2>&1; }
v() { dpkg-query -W -f='${db:Status-Status} ${Version}' "$1" 2>/dev/null | sed -n 's/^installed //p'; }
all() { for p in nx-sec nx-both nx-plain nx-more nx-held nexusos nx-newlib; do printf '%s=%s ' "$p" "$(v "$p")"; done; }
before='nx-sec=1.0 nx-both=1.0 nx-plain=1.0 nx-more=1.0 nx-held=1.0 nexusos=0.1.1 nx-newlib= '

for p in nx-sec nx-both nx-plain nx-more nx-held; do deb "$work/first" "$p" 1.0; done
deb "$work/first" nexusos 0.1.1
dpkg -i "$work"/first/*.deb >/dev/null
apt-mark hold nx-held >/dev/null
rm -rf /var/lib/nexus/apps
deb "$srv/security" nx-sec 1.1
deb "$srv/security" nx-both 1.1
deb "$srv/security" nx-more 1.1 "Depends: nx-newlib"
deb "$srv/security" nx-held 1.1
deb "$srv/debian" nx-plain 1.1
deb "$srv/debian" nx-both 1.2
deb "$srv/debian" nx-newlib 1.0
deb "$srv/ours" nexusos 0.1.2
for s in security debian ours; do
    echo "deb [trusted=yes] http://127.0.0.1:$port/$s ./" >"/etc/apt/sources.list.d/nx-$s.list"
done
# Never a time the computer is in use, whatever the clock says here. Nothing
# about the switch: that is its default.
a choices '{"active_from":0,"active_to":0}' || fail "choices"
indexes

"$appd" offer >"$work/offer" 2>"$work/log" || fail "offer"
marked=$(python3 -c 'import json,sys;print(*sorted(json.load(open(sys.argv[1])).get("security",[])))' "$work/offer")
[[ $marked == "nx-both nx-more nx-sec" ]] || fail "marked as security: '$marked'"
pass "security fixes are told apart by the archive they come from"

# 1. Switched off: the hourly job runs, again and again, and changes nothing.
for _ in 1 2 3; do a tonight || fail "tonight, off"; done
[[ $(all) == "$before" ]] || fail "switched off, yet: $(all)"
[[ ! -e /var/lib/nexus/apps/undo ]] || fail "an undo of nothing"
pass "switched off: no package changed"

# 2. Switched on, but not now: paused, and another program has apt.
a choices '{"auto_fixes":true,"active_from":0,"active_to":0,"paused_until":99999999999}' || fail "pause"
a tonight || fail "tonight, paused"
[[ $(all) == "$before" ]] || fail "paused, yet: $(all)"
pass "paused: not even security fixes"
a choices '{"auto_fixes":true,"active_from":0,"active_to":0}' || fail "on"
python3 -I -c 'import fcntl,time,sys
f=open("/var/lib/dpkg/lock-frontend","w"); fcntl.lockf(f,fcntl.LOCK_EX); print("held",flush=True); time.sleep(60)' >"$work/held" &
holder=$!
for _ in $(seq 100); do grep -q held "$work/held" 2>/dev/null && break; sleep 0.1; done
a tonight || fail "tonight, apt taken"
grep -q '^Nothing' "$work/log" || fail "with apt taken: $(cat "$work/log")"
kill "$holder"; wait "$holder" 2>/dev/null || true
[[ $(all) == "$before" ]] || fail "apt taken, yet: $(all)"
pass "nothing while another program has apt"

# 3. Switched on: security fixes and NexusOS, not the rest, not what would
# bring an ordinary package, not what is held.
apt-get clean
a tonight || fail "tonight, on"
[[ $(all) == 'nx-sec=1.1 nx-both=1.1 nx-plain=1.0 nx-more=1.0 nx-held=1.0 nexusos=0.1.2 nx-newlib= ' ]] ||
    fail "switched on: $(all)"
pass "security fixes and NexusOS installed, nothing else"
"$appd" status | grep -q '"packages":\[[^]]*"nx-sec"' || fail "no undo: $("$appd" status)"
[[ -f /boot/nexus-undo-available ]] || fail "no undo entry for the boot menu"
grep -q 'Upgrade: .*nx-sec' /var/log/apt/history.log || fail "not in the history"
[[ -z $(find /var/cache/apt/archives -name "nx*.deb") ]] || fail "packages left in apt's cache: $(ls /var/cache/apt/archives)"
pass "with an undo, the boot menu's entry and the history; apt's cache left empty"

# 4. Undone, and it stays undone until something newer comes.
a undo || fail "undo"
[[ $(all) == "$before" ]] || fail "after the undo: $(all)"
a tonight || fail "tonight after the undo"
[[ $(all) == "$before" ]] || fail "what was undone came back: $(all)"
pass "undo brings the old versions back, and they stay"
deb "$srv/security" nx-sec 1.3
indexes
a tonight || fail "tonight, newer"
[[ $(v nx-sec) == 1.3 && $(v nx-both) == 1.0 ]] || fail "a newer fix: $(all)"
pass "a newer fix installs"

# 5. No room to keep a way back: not installed, and said.
deb "$work/first" nx-big 1.0 "Installed-Size: 900000000000"
dpkg -i "$work/first/nx-big_1.0_all.deb" >/dev/null
deb "$srv/security" nx-big 1.1
indexes
a tonight && fail "installed without room for an undo"
[[ $(v nx-big) == 1.0 ]] || fail "nx-big: $(v nx-big)"
grep -q 'too little space to keep a way back' /var/lib/nexus/apps/update-failed || fail "not said: $(cat "$work/log")"
a tonight || fail "tried again the same night"
pass "no room for an undo: nothing installed, and the reason is kept for the notice"
