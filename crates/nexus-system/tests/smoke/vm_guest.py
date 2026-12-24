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
    sh("cp -r /t/overlay/. / && systemctl daemon-reload && systemctl reload dbus && udevadm control --reload")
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


BUS = ["org.nexusos.System1", "/org/nexusos/System1", "org.nexusos.System1"]


def call(method, *args, session=True):
    """Ask the helper as the test user: in the active session, or outside any."""
    argv = ["busctl", "--system", "--allow-interactive-authorization=no", "call", *BUS, method, *args]
    if session:
        return in_session(*argv)
    done = subprocess.run(["runuser", "-u", "tester", "--", *argv], capture_output=True, text=True, timeout=60)
    return {"rc": done.returncode, "out": done.stdout + done.stderr}


def refused(result, text):
    assert result["rc"] != 0 and text in result["out"], (text, result)


def index(name, space=""):
    return int(sh(f"{space}cat /sys/class/net/{name}/ifindex"))


def test_helper(d):
    session = sh("loginctl list-sessions --no-legend")
    assert "tester" in session and "tty2" in session, session
    wlan, lo = index("wlan0"), 1
    for local in ("false", "true"):
        for card in (wlan, lo):
            done = call("FirewallUp", "ubu", str(card), local, "0")
            # Opening this computer asks for a password before it looks.
            refused(done, "not a running hotspot" if local == "false" else "Access denied")
    refused(call("FirewallUp", "ubu", "4000", "false", "0"), "there is no interface")
    refused(call("ApAdd", "u", "1"), "not a Wi-Fi interface")
    refused(call("Block", "ay", "2", "1", "2"), "six bytes")
    refused(call("SetChargeLimit", "y", "0"), "20 to 100")
    refused(call("SetChargeLimit", "y", "80"), "no charge limit")
    assert not rules(), rules()
    assert call("FirewallDown")["rc"] == 0
    # Without a session on the screen, as over SSH: nothing at all.
    for method, *args in (("FirewallDown",), ("ApAdd", "u", str(wlan)), ("SetCameraOff", "b", "true"),
                          ("SetMicrophoneOff", "b", "false"), ("SetChargeLimit", "y", "80")):
        refused(call(method, *args, session=False), "Access denied")
    print("   no session: refused; station card, lo, unknown index: refused; bad arguments: refused")

    # An access point the user made under another name is not our hotspot.
    done = call("ApAdd", "u", str(wlan))
    assert done["rc"] == 0, done
    time.sleep(2)
    done = in_session("nmcli", "device", "wifi", "hotspot", "ifname", "nxap0", "con-name", "Other",
                      "ssid", "Other", "password", "other-pass-1")
    assert done["rc"] == 0, done
    refused(call("FirewallUp", "ubu", str(index("nxap0")), "false", "0"), "not a running hotspot")
    assert not rules(), rules()
    assert in_session("nmcli", "connection", "down", "Other")["rc"] == 0
    in_session("nmcli", "connection", "delete", "Other")
    assert call("ApDel")["rc"] == 0 and "nxap0" not in sh("iw dev")
    print("   somebody else's access point: refused")

    time.sleep(34)
    assert sh("systemctl is-active nexus-system", check=False).strip() == "inactive"
    assert not sh("pgrep -f '^/usr/libexec/nexus-system-helper' || true").strip()
    score = sh("systemd-analyze security nexus-system.service --no-pager | tail -1").strip()
    print(f"   leaves after 30 s idle; {score}")
    for method in ("SetCameraOff", "SetMicrophoneOff", "SetLocationOff"):
        refused(call(method, "b", "false"), "Access denied")
    print("   switching on again without the password: refused")
    knows_password()


def knows_password():
    """From here the person "knows the password" for the two actions that ask."""
    pathlib.Path("/etc/polkit-1/rules.d/10-test.rules").write_text(
        'polkit.addRule(function(a, s) { if (s.user == "tester" && s.active && s.local && '
        '(a.id == "org.nexusos.system.privacy.on" || a.id == "org.nexusos.system.hotspot.local-access")) '
        "return polkit.Result.YES; });\n"
    )
    time.sleep(2)


def test_helper_dies(d):
    """The helper is killed; then the desktop goes and does not come back."""
    knows_password()
    start_hotspot(d, allow_local=True)
    assert rules()
    sh("systemctl kill -s KILL nexus-system")
    for _ in range(20):
        if not rules():
            break
        time.sleep(0.5)
    assert not rules(), rules()
    print("   helper killed with the hotspot on: rules gone")
    d.send("hotspot", "stop")
    d.wait("off", lambda d: not d.state["hotspot"]["on"], 20)

    start_hotspot(d, allow_local=True)
    assert rules()
    time.sleep(40)
    assert rules() and "nxap0" in sh("iw dev"), "ended although the desktop is there"
    kill_demo()
    time.sleep(15)
    assert rules() and "nxap0" in sh("iw dev"), "ended too early"
    time.sleep(22)
    assert not rules() and "nxap0" not in sh("iw dev"), (rules(), sh("iw dev"))
    print("   desktop gone for 30 s: hotspot ended, rules gone")
    d = demo()
    d.wait("fresh", lambda d: d.state["hotspot"]["available"] and not d.state["hotspot"]["on"], 30)
    return d


def holder(path, tag):
    """A program of the user that opens `path` and keeps it."""
    (T / "hold.py").write_text("import os, sys, time\nf = os.open(sys.argv[1], os.O_RDONLY | os.O_NONBLOCK)\ntime.sleep(600)\n")
    os.chmod(T / "hold.py", 0o644)
    in_session("sh", "-c", f"python3 /t/hold.py {path} >/tmp/{tag}.log 2>&1 &")
    time.sleep(1)
    assert holding(path), (path, sh(f"cat /tmp/{tag}.log; ls -l {path}", check=False))


def holding(path):
    return sh(f"pgrep -f 'hold.py {path}$' || true").strip()


def can_open(path):
    code = f"import os; os.open('{path}', os.O_RDONLY | os.O_NONBLOCK)"
    return in_session("python3", "-c", code)["rc"] == 0


def switch(method, off):
    done = call(method, "b", "true" if off else "false")
    assert done["rc"] == 0, (method, off, done)
    time.sleep(1)


def nodes(pattern):
    return sh(f"ls {pattern} 2>/dev/null || true").split()


def test_privacy(d):
    knows_password()
    sh("modprobe snd-aloop; modprobe vivid; udevadm settle")
    time.sleep(2)
    capture, playback = nodes("/dev/snd/pcmC*D*c"), nodes("/dev/snd/pcmC*D*p")
    cameras = nodes("/dev/video*")
    assert capture and playback and cameras, (capture, playback, cameras)
    mic, camera = capture[0], cameras[0]
    assert can_open(mic) and can_open(camera), "the user has no access to begin with"

    holder(mic, "mic")
    holder(playback[0], "play")
    switch("SetMicrophoneOff", True)
    assert not holding(mic), "the program recording is still there"
    assert holding(playback[0]), "a program that only plays was closed"
    state = sh("ls -l /dev/snd; getfacl -p /dev/snd/pcm*; journalctl -u nexus-system -n 20 --no-pager", check=False)
    assert not any(can_open(n) for n in capture), state
    assert can_open(playback[0]), state
    # logind hands out access again when the screen comes back to the user.
    sh("chvt 3 && sleep 2 && chvt 2 && sleep 2")
    assert not any(can_open(n) for n in capture), sh("getfacl -p /dev/snd/pcm*")
    print("   microphone off: holder closed, capture refused, playback untouched")
    # Taking the driver off waits until nobody has the card open.
    sh(f"pkill -f 'hold.py {playback[0]}'; sleep 0.5", check=False)
    driver = "/sys/bus/platform/drivers/snd_aloop/"
    sh(f"timeout 20 sh -c 'echo snd_aloop.0 > {driver}unbind'; sleep 1; echo snd_aloop.0 > {driver}bind; udevadm settle")
    time.sleep(2)
    assert nodes("/dev/snd/pcmC*D*c") and not any(can_open(n) for n in nodes("/dev/snd/pcmC*D*c")), sh("ls -l /dev/snd")
    print("   card plugged in again: capture still refused")

    holder(camera, "camera")
    switch("SetCameraOff", True)
    assert not nodes("/dev/video*") or not any(can_open(n) for n in nodes("/dev/video*"))
    print(f"   camera off: {len(nodes('/dev/video*'))} video nodes left, holder "
          f"{'alive with a dead device' if holding(camera) else 'closed'}")
    sh("pkill -f hold.py", check=False)
    sh("fuser -k /dev/video* ; modprobe -r vivid && modprobe vivid && udevadm settle")
    time.sleep(4)
    left = nodes("/dev/video*")
    assert not any(can_open(n) for n in left), (left, sh("ls -l /dev/video*; journalctl -u nexus-privacy -n 20", check=False))
    print("   camera plugged in again: taken away again")
    # What a start does.
    sh("chmod 660 /dev/snd/pcmC*D*c && systemctl restart nexus-privacy")
    assert not any(can_open(n) for n in nodes("/dev/snd/pcmC*D*c"))

    switch("SetCameraOff", False)
    switch("SetMicrophoneOff", False)
    sh("udevadm settle")
    if not nodes("/dev/video*"):
        sh("fuser -k /dev/video* ; modprobe -r vivid && modprobe vivid && udevadm settle")
        time.sleep(2)
    assert all(can_open(n) for n in nodes("/dev/snd/pcmC*D*c")), sh("ls -l /dev/snd; getfacl /dev/snd/pcm* 2>&1", check=False)
    assert any(can_open(n) for n in nodes("/dev/video*")), sh("ls -l /dev/video*", check=False)
    print("   both on again: the user can open them")

    switch("SetLocationOff", True)
    assert os.path.exists("/var/lib/nexus/privacy/location-off")
    if sh("systemctl cat geoclue.service >/dev/null 2>&1 && echo yes || true").strip():
        sh("systemctl start geoclue", check=False)
        assert sh("systemctl is-active geoclue", check=False).strip() != "active"
        switch("SetLocationOff", False)
        sh("systemctl start geoclue")
        print("   location off: GeoClue does not start; on: it does")
    else:
        switch("SetLocationOff", False)
        print("   location: GeoClue is not on this image, only the switch was tried")
    assert not nodes("/var/lib/nexus/privacy/*")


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
    moved = d.event("hotspot", "moved", timeout=90)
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


def reconnect():
    """`nmcli device connect`, once a scan has found the network again."""
    for _ in range(30):
        if subprocess.run("nmcli device connect wlan0", shell=True, capture_output=True).returncode == 0:
            return
        time.sleep(2)
    sh("nmcli device connect wlan0")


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
        reconnect()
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


def join_phone(password="share-pass-123", hidden=False):
    ph = "ip netns exec phone "
    sh("pkill -f phone.conf", check=False)
    time.sleep(1)
    scan = " scan_ssid=1\n" if hidden else ""
    (T / "phone.conf").write_text(f'network={{\n ssid="NexusShare"\n psk="{password}"\n{scan}}}\n')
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


def phone_sees():
    """The names the phone finds by listening."""
    for _ in range(5):
        done = subprocess.run("ip netns exec phone ip link set wlan2 up; ip netns exec phone iw dev wlan2 scan flush",
                              shell=True, capture_output=True, text=True)
        if done.returncode == 0 and "SSID:" in done.stdout:
            return done.stdout
        time.sleep(2)
    return done.stdout


def off(d):
    d.send("hotspot", "stop")
    d.wait("off", lambda d: not d.state["hotspot"]["on"], 20)
    time.sleep(2)
    assert not rules(), rules()
    sh("pkill -f phone.conf", check=False)


def test_extras(d):
    """Hidden name, wrong password, lost upstream, aeroplane mode."""
    d.wait("online", lambda d: network(d)["internet"] == "online", 60)
    state = start_hotspot(d, hidden=True)
    assert "H:true;" in state["qr"], state["qr"]
    assert "NexusShare" not in phone_sees(), "a hidden name was announced"
    join_phone(hidden=True)
    assert reaches("phone", INTERNET, 80)
    print("   hidden: not announced, joined by name, internet")
    off(d)

    start_hotspot(d)
    try:
        join_phone(password="not-the-password")
    except (AssertionError, RuntimeError):
        pass
    else:
        raise AssertionError("joined with a wrong password")
    time.sleep(2)
    assert d.state["hotspot"]["on"] and not any(c["joined"] for c in d.state["hotspot"]["clients"])
    join_phone()
    assert reaches("phone", INTERNET, 80)
    print("   wrong password: not let in, hotspot stays; right one: in")

    d.wait("says online", lambda d: d.state["hotspot"]["online"], 20)
    sh("pkill -f hostapd.conf", check=False)
    # It may step aside for up to half a minute, in case the network only moved.
    time.sleep(5)
    d.wait("on without internet", lambda d: d.state["hotspot"]["on"] and not d.state["hotspot"]["online"], 90)
    time.sleep(2)
    assert rules(), "no rules"
    start_access_point()
    d.wait("says online again", lambda d: d.state["hotspot"]["online"], 90)
    print("   lost upstream: stays on and says so; back: says online")

    d.events.clear()
    d.send("airplane", "set", on=True)
    d.wait("hotspot off", lambda d: not d.state["hotspot"]["on"], 20)
    time.sleep(2)
    assert not rules() and "nxap0" not in sh("iw dev"), (rules(), sh("iw dev"))
    message = d.event("hotspot", "failed", timeout=10)["message"]
    d.events.clear()
    d.send("hotspot", "start", ssid="NexusShare", password="share-pass-123")
    refusal = d.event("hotspot", "failed", timeout=20)["message"]
    assert "Wi-Fi is off" in refusal and not rules(), refusal
    print(f"   aeroplane: off, \"{message}\"; start: \"{refusal}\"")
    d.send("airplane", "set", on=False)
    d.wait("radios on", lambda d: network(d)["wifi_enabled"], 20)
    start_access_point()
    d.wait("reconnected", lambda d: network(d)["wifi_link"] == "connected", 60)


def test_sleep(d):
    """Sleep turns the hotspot off and waking turns it on again."""
    start_hotspot(d)
    sh("echo 0 > /sys/class/rtc/rtc0/wakealarm; echo +8 > /sys/class/rtc/rtc0/wakealarm")
    seen = []
    begin = time.time()
    sh("systemctl suspend")
    d.wait("off before sleeping", lambda d: not d.state["hotspot"]["on"], 20)
    time.sleep(12)
    slept = sh("journalctl -k --no-pager | grep -c 'PM: suspend exit' || true").strip()
    assert slept != "0", sh("journalctl -u systemd-suspend --no-pager | tail", check=False)
    start_access_point()
    state = d.wait("on again", lambda d: d.state["hotspot"]["on"] and d.state["hotspot"], 90)
    for _ in range(20):
        if rules():
            break
        time.sleep(0.5)
    assert state["ssid"] == "NexusShare" and rules(), (state, rules())
    join_phone()
    assert reaches("phone", INTERNET, 80)
    print(f"   sleep: off; wake: on again after {time.time() - begin:.0f} s with rules, phone has internet")
    off(d)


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
    every = ["helper", "connect", "hidden_forget_airplane", "hotspot", "limits", "follow", "survive",
             "helper_dies", "privacy", "extras", "sleep", "restart", "idle"]
    # "connect" is where the others start from.
    wanted = [n for n in every if not sys.argv[1:] or n in sys.argv[1:] or n in ("helper", "connect")]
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
