"""Runs inside the test VM, as root: real NetworkManager on mac80211_hwsim.

phy0 is this computer, phy1 an access point with the "internet" behind it (its
own network namespace), phy2 a phone that joins our hotspot (another one).
"""
import collections
import json
import os
import pathlib
import socket
import subprocess
import sys
import time
import traceback

sys.path.insert(0, "/t")
from common import Demo, usage  # noqa: E402

T = pathlib.Path("/t")
INTERNET = "203.0.113.1"


def sh(command, check=True):
    done = subprocess.run(command, shell=True, capture_output=True, text=True)
    if check and done.returncode:
        raise RuntimeError(f"{command}: {done.stdout}{done.stderr}")
    return done.stdout


def background(command, log):
    return subprocess.Popen(command, shell=True, stdout=open(T / log, "w"), stderr=subprocess.STDOUT)


def start_access_point():
    sh("pkill -f hostapd.conf", check=False)
    time.sleep(1)
    sh("rfkill unblock all")
    background("ip netns exec upstream hostapd /t/hostapd.conf", "hostapd.log")
    time.sleep(2)


def setup():
    sh("dpkg -i /t/debs/*.deb")
    sh("systemctl stop hostapd dnsmasq", check=False)
    sh("install -D -m755 /t/bin/nexus-system-helper /usr/libexec/nexus-system-helper")
    sh("modprobe mac80211_hwsim radios=3")
    time.sleep(2)
    for space, phy, device in (("upstream", "phy1", "wlan1"), ("phone", "phy2", "wlan2")):
        sh(f"ip netns add {space} && iw phy {phy} set netns name {space}")
        sh(f"ip netns exec {space} ip link set lo up")
    up = "ip netns exec upstream "
    # Two networks from one radio, on one bridge; the second hides its name.
    secured = "wpa=2\nwpa_key_mgmt=WPA-PSK\nrsn_pairwise=CCMP\n"
    (T / "hostapd.conf").write_text(
        "interface=wlan1\nbridge=br0\nctrl_interface=/t/hapd\nhw_mode=g\nchannel=6\n"
        f"ssid=Upstream\nbssid=02:00:00:00:01:00\n{secured}wpa_passphrase=upstream-pass\n"
        "bss=wlan1h\nbridge=br0\nbssid=02:00:00:00:01:10\nssid=Stealth\nignore_broadcast_ssid=1\n"
        f"{secured}wpa_passphrase=stealth-pass\n"
    )
    sh(up + "ip link add br0 type bridge && " + up + "ip link set br0 up")
    start_access_point()
    sh(up + "ip addr add 192.168.50.1/24 dev br0")
    sh(up + f"ip addr add {INTERNET}/32 dev lo")
    background(
        up + "dnsmasq -d --conf-file=/dev/null --interface=br0 --bind-interfaces "
        "--dhcp-range=192.168.50.10,192.168.50.50,1h --dhcp-option=3,192.168.50.1 "
        f"--dhcp-option=6,192.168.50.1 --address=/#/{INTERNET} --dhcp-leasefile=/t/up.leases",
        "dnsmasq.log",
    )
    web = T / "web"
    web.mkdir()
    (web / "check").write_text("NetworkManager is online")
    (web / "big").write_bytes(os.urandom(2_000_000))
    background(up + f"python3 -m http.server 80 --bind {INTERNET} --directory {web}", "web.log")
    # A service of this computer that joined devices must not reach.
    background(f"python3 -m http.server 8080 --bind 0.0.0.0 --directory {web}", "local.log")
    pathlib.Path("/etc/NetworkManager/conf.d/99-test.conf").write_text(
        f"[connectivity]\nenabled=true\nuri=http://{INTERNET}/check\ninterval=30\n"
    )
    sh("systemctl restart NetworkManager")
    time.sleep(2)
    # A normal user, logged in on a console: an active session.
    sh("install -D -m644 /t/org.nexus.system.policy /usr/share/polkit-1/actions/org.nexus.system.policy")
    # In netdev, as the person who installed the system is allowed to manage it.
    sh("useradd -m -s /bin/bash -G netdev tester", check=False)
    pathlib.Path("/home/tester/.bash_profile").write_text("exec python3 -B /t/vm_session.py\n")
    drop = pathlib.Path("/etc/systemd/system/getty@tty2.service.d")
    drop.mkdir(parents=True, exist_ok=True)
    (drop / "zz-test.conf").write_text(
        "[Service]\nExecStart=\nExecStart=-/sbin/agetty --autologin tester --noclear %I linux\n"
    )
    sh("chmod 755 /t /t/bin && chmod 755 /t/vm_demo.py /t/bin/* && chmod 644 /t/*.py && chmod 755 /t/vm_demo.py")
    sh("systemctl daemon-reload && systemctl restart getty@tty2 && chvt 2")
    for _ in range(100):
        if os.path.exists("/tmp/session.sock"):
            break
        time.sleep(0.2)
    else:
        raise AssertionError(sh("loginctl; journalctl -u getty@tty2 --no-pager | tail", check=False))


def reaches(space, host, port, path="/check"):
    """Whether an HTTP request from `space` is answered; returns the size."""
    code = (
        "import urllib.request,sys;"
        f"print(len(urllib.request.urlopen('http://{host}:{port}{path}',timeout=4).read()))"
    )
    done = subprocess.run(["ip", "netns", "exec", space, "python3", "-c", code], capture_output=True, text=True)
    return int(done.stdout) if done.returncode == 0 else 0


def in_session(*argv):
    """Run a program as the test user, inside the active session."""
    c = socket.socket(socket.AF_UNIX)
    c.connect("/tmp/session.sock")
    c.sendall((json.dumps({"run": list(argv)}) + "\n").encode())
    data = b""
    while part := c.recv(65536):
        data += part
    return json.loads(data)


HELPER = "/usr/libexec/nexus-system-helper"


def rules():
    """Whatever of ours is in the firewall."""
    text = sh("nft list ruleset")
    return [line.strip() for line in text.splitlines() if "nexus_hotspot" in line]


def demo():
    return Demo("/t/vm_demo.py", ["network", "hotspot", "bluetooth", "power"], log="/t/demo.jsonl")


def demo_pid():
    return int(sh("pgrep -n -f '^/t/bin/nexus-system-demo'"))


def network(d):
    return d.state["network"]


def upstream_entry(d):
    return next(n for n in network(d)["networks"] if n["ssid"] == "Upstream")


def test_connect(d):
    d.wait("NetworkManager", lambda d: network(d)["available"] and network(d)["has_wifi"], 30)

    def found(d):
        try:
            return upstream_entry(d)
        except StopIteration:
            d.send("network", "scan")
            time.sleep(2)

    entry = d.wait("the access point", found, 40)
    assert entry["security"] == "wpa" and entry["saved"] is None, entry

    d.send("network", "connect", ssid="Nowhere", password="whatever-1")
    d.event("network", "connect-failed", failure={"kind": "out-of-range"}, timeout=45)
    print("   out of range: told apart")
    begin = time.time()
    d.send("network", "connect", ssid="Upstream", password="wrong-password")
    d.event("network", "connect-failed", failure={"kind": "wrong-password"}, timeout=45)
    print(f"   wrong password: reported after {time.time() - begin:.1f} s")
    d.events.clear()
    begin = time.time()
    d.send("network", "connect", ssid="Upstream", password="upstream-pass")
    d.event("network", "connected", timeout=45)
    print(f"   connected after {time.time() - begin:.1f} s")
    d.wait("internet reached", lambda d: network(d)["internet"] == "online", 60)
    entry = upstream_entry(d)
    assert entry["link"] == "connected" and entry["saved"], entry


def test_polkit(d):
    session = sh("loginctl list-sessions --no-legend")
    assert "tester" in session and "tty2" in session, session
    for mode in ("open", "closed"):
        for card in ("wlan0", "nxap0", "lo"):
            done = in_session("pkexec", HELPER, "firewall-up", mode, card)
            assert done["rc"] == 1 and "is not a running hotspot" in done["out"], (mode, card, done)
    assert not rules(), rules()
    done = in_session("pkexec", HELPER, "firewall-down")
    assert done["rc"] == 0, done
    outside = subprocess.run(["runuser", "-u", "tester", "--", "pkexec", "--disable-internal-agent", HELPER, "firewall-down"],
                             capture_output=True, text=True, timeout=30)
    assert outside.returncode in (126, 127), outside
    print("   active session: allowed without a password; not a running hotspot: refused; "
          f"no session: pkexec exit {outside.returncode}")


def saved_names(d):
    return sorted(n["ssid"] for n in network(d)["networks"] if n["saved"])


def test_hidden_forget_airplane(d):
    d.events.clear()
    d.send("network", "connect", ssid="Stealth", password="stealth-pass", hidden=True, security="wpa")
    d.event("network", "connected", name="Stealth", timeout=45)
    d.wait("online", lambda d: network(d)["internet"] == "online", 60)
    assert "Stealth" in saved_names(d), network(d)
    print("   hidden network: joined")
    d.send("network", "forget", ssid="Stealth")
    d.wait("forgotten", lambda d: "Stealth" not in saved_names(d), 30)
    assert "Stealth" not in sh("nmcli -t -f NAME connection show")
    d.wait("back on the saved one", lambda d: upstream_entry(d)["link"] == "connected", 60)
    print("   forget: profile gone, back on the saved network")
    d.send("airplane", "set", on=True)
    d.wait("radios off", lambda d: network(d)["radios_off"] or not network(d)["wifi_enabled"], 20)
    assert "disabled" in sh("nmcli radio wifi")
    d.send("airplane", "set", on=False)
    d.wait("radios on", lambda d: network(d)["wifi_enabled"], 20)
    # rfkill is one switch for the whole kernel: it took the simulated access
    # point down too, and hostapd does not come back by itself.
    start_access_point()
    d.wait("reconnected", lambda d: network(d)["wifi_link"] == "connected", 60)
    d.wait("online", lambda d: network(d)["internet"] == "online", 60)
    print("   airplane mode: Wi-Fi off, on again and reconnected")


def test_limits(d):
    start_hotspot(d, limit_mb=1)
    join_phone()
    reaches("phone", INTERNET, 80, "/big")
    d.event("hotspot", "limit-reached", timeout=30)
    d.wait("off", lambda d: not d.state["hotspot"]["on"], 20)
    time.sleep(2)
    assert not rules() and "nxap0" not in sh("iw dev"), rules()
    print("   data limit 1 MB: turned off, rules gone")
    sh("pkill -f phone.conf", check=False)
    begin = time.time()
    start_hotspot(d, auto_off_minutes=1)
    d.event("hotspot", "auto-off", timeout=100)
    took = time.time() - begin
    time.sleep(2)
    assert 55 < took < 90 and not rules(), (took, rules())
    print(f"   auto-off with nobody joined: after {took:.0f} s")


def test_follow(d):
    start_hotspot(d)
    join_phone()
    d.events.clear()
    sh("ip netns exec upstream hostapd_cli -p /t/hapd -i wlan1 chan_switch 5 2462")
    moved = d.event("hotspot", "moved", timeout=60)
    state = d.wait("hotspot back", lambda d: d.state["hotspot"]["on"] and d.state["hotspot"]["frequency"] == 2462
                   and d.state["hotspot"], 30)
    assert moved["channel"] == 11 and state["channel"] == 11, (moved, state)
    assert any("nxap0" in line or "nexus_hotspot" in line for line in rules()), "no rules after the move"
    assert network(d)["wifi_link"] == "connected", network(d)
    join_phone()
    assert reaches("phone", INTERNET, 80), "no internet after the move"
    mine = json.loads(sh("ip -j -4 addr show wlan0"))[0]["addr_info"][0]["local"]
    assert not reaches("phone", mine, 8080)
    print("   channel follow: 6 to 11, phone rejoined, rules in place")
    d.send("hotspot", "stop")
    d.wait("off", lambda d: not d.state["hotspot"]["on"], 20)
    sh("pkill -f phone.conf", check=False)


def exposed():
    """Whether a computer on the network wlan0 has joined reaches port 8080."""
    for _ in range(30):
        found = json.loads(sh("ip -j -4 addr show wlan0"))
        if found and found[0]["addr_info"]:
            return reaches("upstream", found[0]["addr_info"][0]["local"], 8080)
        time.sleep(1)
    raise AssertionError("wlan0 got no address")


def kill_demo():
    sh(f"kill -9 {demo_pid()}")
    time.sleep(1)


def test_survive(d):
    """The shell dies with the hotspot on, twice; then the card is a client."""
    start_hotspot(d, allow_local=True)
    join_phone()
    kill_demo()
    d = demo()
    state = d.wait("adopted", lambda d: d.state["hotspot"]["on"] and d.state["hotspot"], 30)
    assert state["ssid"] == "NexusShare" and state["password"] == "share-pass-123", state
    d.wait("client known", lambda d: d.state["hotspot"]["clients"], 20)
    assert rules() and reaches("phone", INTERNET, 80)
    print("   after kill -9 and restart: hotspot picked up, client listed, rules in place")
    d.send("hotspot", "stop")
    d.wait("off", lambda d: not d.state["hotspot"]["on"], 20)
    time.sleep(2)
    assert not rules(), rules()
    sh("pkill -f phone.conf", check=False)

    # The card itself as the access point, open to this computer: the case
    # where leftover rules would matter.
    for ending in ("nmcli connection down 'NexusOS Hotspot'", "systemctl stop NetworkManager"):
        sh("nmcli device disconnect wlan0")
        time.sleep(3)
        state = start_hotspot(d, allow_local=True)
        assert not state["shares_radio"], state
        assert any("wlan0" in line for line in sh("nft list table inet nexus_filter").splitlines()), "not on wlan0"
        join_phone()
        assert reaches("phone", "10.42.0.1", 8080), "open hotspot does not open"
        kill_demo()
        assert rules(), "rules went although the hotspot still runs"
        sh("pkill -f phone.conf", check=False)
        sh(ending)
        for _ in range(20):
            if not rules():
                break
            time.sleep(0.5)
        assert not rules(), (ending, rules())
        if "systemctl" in ending:
            sh("systemctl start NetworkManager")
            time.sleep(3)
        sh("nmcli device connect wlan0")
        assert not exposed(), f"port 8080 is open to the joined network after: {ending}"
        print(f"   {ending.split(' ')[0]} {'stop NetworkManager' if 'systemctl' in ending else 'connection down'} "
              "with the service killed: rules gone, port 8080 closed to the network joined next")
        d = demo()
        d.wait("cleaned", lambda d: d.state["hotspot"]["available"] and not d.state["hotspot"]["on"], 30)
    return d


def start_hotspot(d, **extra):
    d.events.clear()
    d.send("hotspot", "start", ssid="NexusShare", password="share-pass-123", **extra)
    d.wait("hotspot on", lambda d: d.state["hotspot"]["on"], 45)
    return d.state["hotspot"]


def join_phone():
    ph = "ip netns exec phone "
    sh("pkill -f phone.conf", check=False)
    time.sleep(1)
    (T / "phone.conf").write_text('network={\n ssid="NexusShare"\n psk="share-pass-123"\n}\n')
    (T / "dhcp.sh").write_text(
        "#!/bin/sh\n[ \"$1\" = bound ] && ip addr flush dev $interface && "
        "ip addr add $ip/$mask dev $interface && ip route add default via $router\ntrue\n"
    )
    sh("chmod +x /t/dhcp.sh")
    sh(ph + "wpa_supplicant -B -i wlan2 -c /t/phone.conf")
    for _ in range(60):
        if "Connected to" in sh(ph + "iw dev wlan2 link", check=False):
            break
        time.sleep(0.5)
    else:
        raise AssertionError("the phone did not join")
    try:
        sh(ph + "busybox udhcpc -i wlan2 -s /t/dhcp.sh -n -q -t 8")
    except RuntimeError:
        for command in (
            "journalctl -u NetworkManager --no-pager | grep -i 'dnsmasq\\|nxap0\\|shar' | tail -30",
            "nft list ruleset", "pgrep -af dnsmasq", "ip addr show nxap0", ph + "iw dev wlan2 link",
            "iw dev", ph + "ip -s link show wlan2", "ip -s link show nxap0",
        ):
            print(f"--- {command}\n{sh(command, check=False)}")
        raise


def test_hotspot(d):
    assert "policy drop" in sh("nft list table inet nexus_filter"), "the distribution's firewall is not loaded"
    d.wait("chip can share", lambda d: d.state["hotspot"]["available"], 20)
    print(f"   capability: {d.state['hotspot']['capability']}")
    state = start_hotspot(d)
    upstream = upstream_entry(d)
    assert state["shares_radio"] and state["frequency"] == upstream["frequency"] == 2437, (state, upstream)
    assert state["qr"] == "WIFI:T:WPA;S:NexusShare;P:share-pass-123;;", state["qr"]
    assert network(d)["wifi_link"] == "connected", network(d)
    assert "nxap0" in sh("iw dev") and "nexus_hotspot" in sh("nft list tables")
    join_phone()
    assert reaches("phone", INTERNET, 80), "the phone has no internet"
    assert "Address" in sh("ip netns exec phone busybox nslookup example.org 10.42.0.1", check=False), "no names"
    mine = json.loads(sh("ip -j -4 addr show wlan0"))[0]["addr_info"][0]["local"]
    for host in ("10.42.0.1", mine):
        assert not reaches("phone", host, 8080), f"the phone reaches this computer at {host}"
    print("   phone: internet yes, names yes, this computer's port 8080 no (both addresses)")
    assert reaches("phone", INTERNET, 80, "/big") == 2_000_000
    state = d.wait(
        "client counted",
        lambda d: d.state["hotspot"]["clients"] and d.state["hotspot"]["used_bytes"] > 2_000_000 and d.state["hotspot"],
        20,
    )
    client = state["clients"][0]
    print(f"   client {client['ip']} name={client['name']} used={state['used_bytes']} bytes")
    d.send("hotspot", "block", mac=client["mac"])
    time.sleep(3)
    assert not reaches("phone", INTERNET, 80), "a blocked phone still has internet"
    d.send("hotspot", "unblock", mac=client["mac"])
    time.sleep(2)
    join_phone()
    assert reaches("phone", INTERNET, 80), "unblocking did not help"
    print("   block: cut off; unblock: back")

    d.send("hotspot", "stop")
    d.wait("off", lambda d: not d.state["hotspot"]["on"], 20)
    time.sleep(2)
    assert "nxap0" not in sh("iw dev") and "nexus_hotspot" not in sh("nft list ruleset")
    assert network(d)["wifi_link"] == "connected"
    print("   stop: interface and rules gone, still connected")

    # The same check the other way round, so that "no" above means something.
    start_hotspot(d, allow_local=True)
    join_phone()
    assert reaches("phone", "10.42.0.1", 8080), "allow_local did not open this computer"
    d.send("hotspot", "stop")
    d.wait("off again", lambda d: not d.state["hotspot"]["on"], 20)
    sh("pkill -f phone.conf", check=False)


def test_restart(d):
    sh("systemctl stop NetworkManager")
    d.wait("gone", lambda d: not network(d)["available"], 15)
    d.wait("hotspot knows", lambda d: not d.state["hotspot"]["available"], 15)
    sh("systemctl start NetworkManager")
    d.wait("back", lambda d: network(d)["available"], 30)
    d.wait("reconnected", lambda d: network(d)["wifi_link"] == "connected", 60)
    d.wait("online", lambda d: network(d)["internet"] == "online", 60)


def test_idle(d):
    d.wait("connected", lambda d: network(d)["wifi_link"] == "connected", 60)
    time.sleep(20)
    watch = background("dbus-monitor --system \"type='signal'\"", "signals.log")
    result = usage(demo_pid(), 30)
    watch.kill()
    sh("pkill dbus-monitor", check=False)
    seen = collections.Counter()
    for line in (T / "signals.log").read_text().splitlines():
        if line.startswith("signal "):
            fields = dict(f.split("=", 1) for f in line.replace(";", "").split() if "=" in f)
            seen[f"{fields.get('interface')}.{fields.get('member')} {fields.get('path')}"] += 1
    print(f"   idle, connected to Wi-Fi: {result}")
    print(f"   signals on the system bus meanwhile: {dict(seen)}")
    ours = {k: v for k, v in result["woken_threads"].items() if not k.startswith("blocking-")}
    assert result["wakeups"] <= 6, result
    assert not ours or sum(ours.values()) <= 6, ours


def main():
    os.environ.update(XDG_RUNTIME_DIR="/t/run", XDG_STATE_HOME="/t/state", HOME="/root")
    pathlib.Path("/t/run").mkdir(mode=0o700, exist_ok=True)
    setup()
    d = demo()
    failed = 0
    wanted = ["polkit", "connect", "hidden_forget_airplane", "hotspot", "limits", "follow", "survive", "restart", "idle"]
    for name in wanted:
        try:
            d = globals()[f"test_{name}"](d) or d
            print(f"ok   {name}", flush=True)
        except Exception:
            failed += 1
            traceback.print_exc(file=sys.stdout)
            print(f"FAIL {name}", flush=True)
            # Start the next one from a known state.
            sh("pkill -9 -f '^/t/bin/nexus-system-demo'; pkill -f phone.conf", check=False)
            sh("systemctl start NetworkManager; nmcli connection down 'NexusOS Hotspot'", check=False)
            start_access_point()
            sh("nmcli device connect wlan0", check=False)
            d = demo()
            d.wait("services", lambda d: d.state["network"]["available"] and d.state["hotspot"], 30)
    print(f"VM: {len(wanted) - failed} passed, {failed} failed")
    d.proc.kill()


main()
