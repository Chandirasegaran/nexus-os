#!/usr/bin/env bash
# Large downloads: the window, the host that our Firefox add-on talks to, and
# the add-on itself in Firefox ESR. Two "lines" are two addresses of the
# loopback, told by a fake NetworkManager; the speed of real lines is
# tools/dev/get-netns.sh.
# It writes Boost's mark in /run/nexus-system as boost.sh does, so the two must
# not run beside each other:
# accounts
source "$(dirname "$0")/lib.sh"
if [[ ! -f /.dockerenv && ${NEXUS_BOOST_THROWAWAY:-} != 1 ]] || [[ $(id -u) != 0 ]]; then
    echo "SKIP [$name]: it writes /run/nexus-system/boost, which only a throwaway container allows"
    exit 0
fi
if ! python3 -c 'import dbusmock, dbus' 2>/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock in this image"
    exit 0
fi
# The test server is reached directly.
unset http_proxy https_proxy HTTPS_PROXY all_proxy ALL_PROXY
rm -rf /run/nexus-system
mkdir -p /run/nexus-system
trap 'kill $(jobs -p) 2>/dev/null || true; pkill -f "^$bin/nexus-get" 2>/dev/null || true; rm -rf /run/nexus-system' EXIT

cat >"$XDG_RUNTIME_DIR/system.conf" <<CONF
<busconfig><type>session</type><listen>unix:path=$XDG_RUNTIME_DIR/system.bus</listen>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
dbus-daemon --config-file "$XDG_RUNTIME_DIR/system.conf" --nofork >"$out/dbus.log" 2>&1 &
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system.bus"
for _ in $(seq 100); do [[ -S "$XDG_RUNTIME_DIR/system.bus" ]] && break; sleep 0.05; done
python3 -m dbusmock --system --template networkmanager >"$out/nm.log" 2>&1 &
sleep 2
python3 -I -B - "$root/tools/dev/smoke" <<'PY'
import runpy, sys, dbus
mocks = runpy.run_path(sys.argv[1] + "/boost-mocks.py", run_name="mocks")
o = mocks["obj"]("/org/freedesktop/NetworkManager", "org.freedesktop.DBus.Mock")
o.AddEthernetDevice("eth0", "eth0", 20)
o.AddWiFiDevice("wl0", "wl0", 30)
found = mocks["devices"]()
mocks["line"](found["ethernet"], "ethernet", "lo", 1, "Wired connection 1")
mocks["line"](found["wifi"], "wifi", "lo", 2, "Home")
# Addresses of the loopback, so that curl can really send from them.
for number in (1, 2):
    address = dbus.Array([dbus.Dictionary(
        {"address": f"127.0.0.{number + 1}", "prefix": dbus.UInt32(24)}, signature="sv")],
        signature="a{sv}")
    mocks["obj"](f"/org/freedesktop/NetworkManager/IP4Config/{number}", "org.freedesktop.DBus.Mock"
                 ).UpdateProperties("org.freedesktop.NetworkManager.IP4Config",
                                    {"AddressData": address}, signature="sa{sv}")
PY
printf '%s\n' aaaaaaaa-0000-0000-0000-000000000001 bbbbbbbb-0000-0000-0000-000000000002 >/run/nexus-system/boost

mkdir -p "$HOME/www" "$HOME/dl" "$XDG_CONFIG_HOME/nexus"
head -c 60000000 /dev/urandom >"$HOME/www/big.iso"
head -c 1000000 /dev/urandom >"$HOME/www/small.iso"
port=8731
# About 8 MB/s for each connection.
python3 -I -B "$root/tools/dev/smoke/get-server.py" "$HOME/www" $port --pace 2 >"$out/server.log" 2>"$out/server.err" &
wait_for "$out/server.err" '^ready$'
url="http://127.0.0.1:$port"
# Requests from the lines, which only nexus-get makes.
from_lines() { grep -cE '^127\.0\.0\.[23] ' "$out/server.log" || true; }

export NEXUS_GET_DEBUG="$XDG_RUNTIME_DIR/get.sock"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
start_comp
st() { # python expression on the window's state
    python3 -c 'import json,os,socket,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_GET_DEBUG"]); s.sendall(b"state\n")
w=json.loads(s.makefile().read())["windows"][-1]; a=w["app"]
v=eval(sys.argv[1]); print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
is() { # what want expression: waits for it
    for _ in $(seq 150); do [[ $(st "$3" 2>/dev/null) == "$2" ]] && break; sleep 0.1; done
    expect "$1" "$2" st "$3"
}

# The host, spoken to as Firefox does: a length and then JSON.
cat >"$out/talk.py" <<'PY'
import json, struct, subprocess, sys, threading
host = subprocess.Popen(sys.argv[1:], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
def hear():
    while True:
        head = host.stdout.read(4)
        if len(head) < 4:
            return
        print(host.stdout.read(struct.unpack("=I", head)[0]).decode(), flush=True)
threading.Thread(target=hear, daemon=True).start()
for line in sys.stdin:
    body = line.strip().encode()
    host.stdin.write(struct.pack("=I", len(body)) + body)
    host.stdin.flush()
host.stdin.close()
host.wait(timeout=20)
PY
mkfifo "$XDG_RUNTIME_DIR/to-host"
env WAYLAND_DISPLAY="$sock" python3 -I -B "$out/talk.py" "$bin/nexus-get" --firefox \
    <"$XDG_RUNTIME_DIR/to-host" >"$out/host.log" 2>"$out/host.err" &
talk=$!
exec 7>"$XDG_RUNTIME_DIR/to-host"
say() { echo "$1" >&7; }
job() { # id path name [size]
    say "{\"type\":\"get\",\"id\":$1,\"url\":\"$url/$2\",\"path\":\"$HOME/dl/$3\",\"size\":${4:-60000000},\"cookie\":\"session=good\"}"
}

say '{"type":"ask","id":1}'
wait_for "$out/host.log" '"boost":true'
pass "the host says Boost shares two lines"
job 1 noranges-big.iso no.iso
wait_for "$out/host.log" '"id":1,"type":"refused"'
job 2 small.iso small.iso 1000000
wait_for "$out/host.log" '"id":2,"type":"refused"'
job 3 big.iso .hidden.iso
wait_for "$out/host.log" '"id":3,"type":"refused"'
[[ -z $(ls -A "$HOME/dl") ]] || fail "a refused download left something: $(ls -A "$HOME/dl")"
pass "no parts, too small or a hidden name: refused, nothing written"

: >"$out/server.log"
job 4 private-big.iso big.iso
wait_for "$out/host.log" '"id":4,"type":"started"'
say '{"type":"taken","id":4}'
is "one row" 1 'len(a["rows"])'
python3 -c 'import json,os,socket
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_GET_DEBUG"]); s.sendall(b"stats\n")
v=json.loads(s.makefile().read())
print("   first frame after", v["first_draw_ms"], "ms, PSS", v["pss_kb"]//1024, "MB")'
for _ in $(seq 100); do p=$(st 'a["rows"][0]["percent"]' 2>/dev/null || true); ((${p:-0} >= 10)) && break; sleep 0.05; done
shot dark-running
[[ $(st 'a["title"]') =~ ^[0-9]+\ %\ ·\ Downloads$ ]] || fail "the title does not start with the percent: $(st 'a["title"]')"
# Both stand on the loopback here, so either may be named first.
is "both lines" true 'all(n in a["rows"][0]["words"] for n in ("Ethernet", "Home", " and "))'
key alt+F4
sleep 0.8
shot dark-close-asked
key Return
sleep 0.3
[[ $(stat_of windows) != 0 ]] || fail "Enter closed the window during a download"
wait_for "$out/host.log" '"id":4,"type":"done"'
is "done" true 'a["rows"][0]["done"]'
sleep 0.5
shot dark-done
cmp "$HOME/www/big.iso" "$HOME/dl/big.iso" || fail "the file differs"
[[ $(ls -A "$HOME/dl") == big.iso ]] || fail "left over: $(ls -A "$HOME/dl")"
grep -q '^127\.0\.0\.2 ' "$out/server.log" && grep -q '^127\.0\.0\.3 ' "$out/server.log" || fail "not over both lines"
! grep -E '^127\.0\.0\.[23] .* -$' "$out/server.log" | grep -q . || fail "a request without the cookie"
! grep -qa 'session=good\|private-big' "$out/host.err" "$out/comp.log" || fail "an address or a cookie was logged"
[[ $(st 'a["title"]') == Downloads ]] || fail "title when done: $(st 'a["title"]')"
pass "handed over: over both lines, the same file, the cookie with each part"

printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
job 5 big.iso second.iso
wait_for "$out/host.log" '"id":5,"type":"started"'
say '{"type":"taken","id":5}'
sleep 1.5
shot light-running
wait_for "$out/host.log" '"id":5,"type":"done"'
sleep 0.5
shot light-done
cmp "$HOME/www/big.iso" "$HOME/dl/second.iso" || fail "the second file differs"

# Never taken: Firefox kept it, and nothing stays here.
job 6 big.iso third.iso
wait_for "$out/host.log" '"id":6,"type":"started"'
say '{"type":"cancel","id":6}'
for _ in $(seq 50); do [[ ! -e $HOME/dl/third.iso.part ]] && break; sleep 0.1; done
[[ ! -e $HOME/dl/third.iso.part && ! -e $HOME/dl/third.iso ]] || fail "a job never taken stayed"
is "its row went too" 2 'len(a["rows"])'
job 7 big.iso fourth.iso
wait_for "$out/host.log" '"id":7,"type":"started"'
exec 7>&-
wait $talk || fail "the host did not end"
for _ in $(seq 50); do [[ ! -e $HOME/dl/fourth.iso.part ]] && break; sleep 0.1; done
[[ ! -e $HOME/dl/fourth.iso.part ]] || fail "Firefox went before it took over, yet the part stayed"
pass "a job that was never taken leaves nothing"

# Nothing is drawn while nothing changes.
sleep 4
idle=$(grep -o 'frames/s=[0-9]*' "$out/comp.log" | tail -n 2 | tr '\n' ' ')
[[ $idle == "frames/s=0 frames/s=0 " ]] || fail "pictures are drawn while idle: $idle"
pkill -f "^$bin/nexus-get" || true
for _ in $(seq 50); do [[ $(stat_of windows) == 0 ]] && break; sleep 0.1; done
pass "the window"

if ! command -v firefox-esr >/dev/null; then
    echo "SKIP [$name]: no firefox-esr, so the add-on was not tried"
    stop_comp
    exit 0
fi
# The add-on in Firefox ESR, which takes it unsigned in a throwaway profile.
# The host is set up for this test's home folder only.
"$root/tools/addon/pack.sh" "$out/addon.xpi"
hosts="$HOME/.mozilla/native-messaging-hosts"
mkdir -p "$hosts"
printf '#!/bin/sh\nexec "%s/nexus-get" --firefox 2>>"%s/host.err"\n' "$bin" "$out" >"$HOME/firefox-host"
chmod +x "$HOME/firefox-host"
sed "s|/usr/libexec/nexus-get-firefox|$HOME/firefox-host|" "$root/apps/nexus-get/data/org.nexusos.get.json" >"$hosts/org.nexusos.get.json"
profile() { # name
    mkdir -p "$HOME/$1/extensions"
    cp "$out/addon.xpi" "$HOME/$1/extensions/nexus-get@nexusos.org.xpi"
    cat >"$HOME/$1/user.js" <<JS
user_pref("xpinstall.signatures.required", false);
user_pref("extensions.autoDisableScopes", 0);
user_pref("extensions.startupScanScopes", 1);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.aboutwelcome.enabled", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);
user_pref("browser.download.folderList", 2);
user_pref("browser.download.dir", "$HOME/$1-dl");
user_pref("browser.download.useDownloadDir", true);
user_pref("browser.download.always_ask_before_handling_new_types", false);
user_pref("network.proxy.type", 0);
user_pref("browser.dom.window.dump.enabled", true);
user_pref("devtools.console.stdout.chrome", true);
user_pref("devtools.console.stdout.content", true);
JS
    mkdir -p "$HOME/$1-dl"
}
ff=""
browse() { # profile address
    env WAYLAND_DISPLAY="$sock" MOZ_ENABLE_WAYLAND=1 firefox-esr --no-remote --profile "$HOME/$1" \
        "$2" >>"$out/firefox-$1.log" 2>&1 &
    ff=$!
}
# In its first seconds Firefox does not tell add-ons like ours what it loads, so
# a download that Firefox is started with stays with it. Here it runs first, and
# the address is typed as a person does.
open_firefox() { # profile
    browse "$1" about:blank
    for _ in $(seq 600); do [[ $(addon "$1") == *"active=True"* ]] && break; sleep 0.1; done
    [[ $(addon "$1") == *"active=True"* ]] || why "$1" "Firefox did not take the add-on"
    for _ in $(seq 600); do [[ $(stat_of windows) != 0 ]] && break; sleep 0.1; done
    sleep 6
}
go() { # address
    key ctrl+l
    sleep 0.5
    xdotool type --delay 40 "$1"
    key Return
}
addon() { # profile: what Firefox says of it
    python3 -I -c 'import json, sys
try:
    all = json.load(open(sys.argv[1] + "/extensions.json"))["addons"]
except (OSError, ValueError):
    all = []
mine = [a for a in all if a["id"].startswith("nexus-get@")]
print(*["active=%s version=%s signed=%s" % (a.get("active"), a.get("version"), a.get("signedState"))
        for a in mine] or ["not known, of %d" % len(all)])' "$HOME/$1"
}
# The check on GitHub shows lines that begin with FAIL, and only their start.
why() { # profile words
    echo "FAIL [$name]: add-on: $(addon "$1")"
    echo "FAIL [$name]: server: $(tr -d '\0' <"$out/server.log" | tr '\n' ';' | cut -c1-170)"
    echo "FAIL [$name]: files: $(ls -A "$HOME/$1-dl" | tr '\n' ' ')"
    echo "FAIL [$name]: host: $(tr '\n' ';' <"$out/host.err" | tail -c 170)"
    grep -iE 'nexus-get|native|background.js|extension' "$out/firefox-$1.log" | tail -n 5 | cut -c1-170 | sed "s/^/FAIL [$name]: firefox: /" || true
    fail "$2"
}
quit() {
    kill $ff 2>/dev/null || true
    wait $ff 2>/dev/null || true
    pkill -f "^$bin/nexus-get" || true
    sleep 1
}
arrived() { # file: whole, under its own name, and nothing else left
    for _ in $(seq 900); do
        cmp -s "$HOME/www/big.iso" "$1" && return 0
        sleep 0.1
    done
    fail "did not arrive: $1: $(ls -lA "$(dirname "$1")")"
}

profile take
open_firefox take
: >"$out/server.log"
go "$url/signin"
for _ in $(seq 600); do (($(from_lines) > 0)) && break; sleep 0.1; done
(($(from_lines) > 0)) || why take "Firefox did not hand the download over"
sleep 1
shot firefox-handed-over
arrived "$HOME/take-dl/big.iso"
sleep 2
[[ $(ls -A "$HOME/take-dl") == big.iso ]] || fail "Firefox's own download stayed: $(ls -A "$HOME/take-dl")"
! grep -E '^127\.0\.0\.[23] .* -$' "$out/server.log" | grep -q . || fail "a part without the cookie"
quit
pass "Firefox hands a large download with a cookie over"

profile little
open_firefox little
: >"$out/server.log"
go "$url/small.iso"
for _ in $(seq 600); do cmp -s "$HOME/www/small.iso" "$HOME/little-dl/small.iso" && break; sleep 0.1; done
cmp "$HOME/www/small.iso" "$HOME/little-dl/small.iso" || fail "the small file did not arrive"
(($(from_lines) == 0)) || fail "a small file was handed over"
quit
pass "a small file stays with Firefox"

rm "$hosts/org.nexusos.get.json"
profile nohost
open_firefox nohost
: >"$out/server.log"
go "$url/big.iso"
arrived "$HOME/nohost-dl/big.iso"
(($(from_lines) == 0)) || fail "there is no host, yet the lines were used"
quit
pass "without the host Firefox downloads it itself"
stop_comp
