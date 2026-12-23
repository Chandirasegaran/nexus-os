"""Fake NetworkManager, BlueZ, UPower, logind, power profiles and MPRIS on
private buses, and a real PipeWire with null sinks. Run by
tools/dev/smoke-system.sh inside its container."""
import os
import pathlib
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import time
import traceback
import wave

import dbus

sys.path.insert(0, os.path.dirname(__file__))
from common import Demo, usage  # noqa: E402

BIN = os.environ.get("NEXUS_BIN", "/target/debug")
HERE = pathlib.Path(__file__).resolve().parent
SRC = HERE.parents[3]
WORK = pathlib.Path(tempfile.mkdtemp(prefix="nexus-system-"))
NM = "org.freedesktop.NetworkManager"
MOCK = "org.freedesktop.DBus.Mock"
children = []


def start(*args, env=None, quiet=True):
    log = open(WORK / f"{pathlib.Path(args[0]).name}.log", "a")
    child = subprocess.Popen(args, env=env, stdout=log, stderr=log)
    children.append(child)
    return child


def bus(name):
    path = WORK / name
    config = WORK / f"{name}.conf"
    config.write_text(f"""<busconfig><type>session</type><listen>unix:path={path}</listen>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>""")
    start("dbus-daemon", "--config-file", str(config), "--nofork")
    for _ in range(100):
        if path.exists():
            return f"unix:path={path}"
        time.sleep(0.05)
    raise RuntimeError("no bus")


def wait_name(address, name):
    b = dbus.bus.BusConnection(address)
    for _ in range(200):
        if b.name_has_owner(name):
            return b
        time.sleep(0.05)
    raise RuntimeError(f"{name} did not appear")


MOCKS = []
demo_env = {}


def mock(template, name, parameters=None):
    args = [sys.executable, "-m", "dbusmock", "--system", "--template", template]
    if parameters:
        args += ["--parameters", parameters]
    child = start(*args)
    MOCKS.append(child)
    return child, wait_name(os.environ["DBUS_SYSTEM_BUS_ADDRESS"], name)


def test_network(demo):
    system = os.environ["DBUS_SYSTEM_BUS_ADDRESS"]
    demo.wait("unavailable without NetworkManager", lambda d: d.state["network"]["available"] is False)
    child, b = mock("networkmanager", NM)
    demo.wait("NetworkManager appearing", lambda d: d.state["network"]["available"])
    manager = dbus.Interface(b.get_object(NM, "/org/freedesktop/NetworkManager"), MOCK)
    wifi = manager.AddWiFiDevice("wlan0", "wlan0", 30)
    manager.AddEthernetDevice("eth0", "eth0", 20)
    # (path, name, ssid, address, mode, MHz, rate, strength, rsn flags)
    manager.AddAccessPoint(wifi, "a1", "Home", "00:11:22:33:44:01", 2, 2437, 54000, 60, 0x100)
    manager.AddAccessPoint(wifi, "a2", "Home", "00:11:22:33:44:02", 2, 5180, 54000, 80, 0x100)
    manager.AddAccessPoint(wifi, "a3", "Cafe", "00:11:22:33:44:03", 2, 2412, 54000, 40, 0)
    state = demo.wait(
        "merged networks",
        lambda d: len(d.state["network"]["networks"]) == 2 and d.state["network"],
    )
    home = state["networks"][0]
    assert (home["ssid"], home["strength"], home["frequency"], home["security"]) == ("Home", 80, 5180, "wpa"), home
    assert state["wifi_device"] == "wlan0" and state["wifi_link"] == "disconnected", state
    assert state["wired"][0]["name"] == "eth0" and state["wired"][0]["link"] == "off", state

    demo.send("network", "connect", ssid="Nowhere", password="whatever1")
    demo.event("network", "connect-failed", name="Nowhere", failure={"kind": "out-of-range"})
    demo.send("network", "connect", ssid="Home")
    demo.event("network", "connect-failed", name="Home", failure={"kind": "password-needed"})

    # A wrong password: the mock answers like NetworkManager, asking again.
    manager.AddMethod(
        NM, "AddAndActivateConnection", "a{sa{sv}}oo", "oo",
        "ret = ('/org/freedesktop/NetworkManager/Settings/77', '/org/freedesktop/NetworkManager/ActiveConnection/77')",
    )
    device = dbus.Interface(b.get_object(NM, wifi), MOCK)
    device.AddMethod(NM + ".Device", "Disconnect", "", "", "")
    demo.send("network", "connect", ssid="Home", password="wrong-password")
    time.sleep(0.5)
    device.EmitSignal(NM + ".Device", "StateChanged", "uuu", [dbus.UInt32(60), dbus.UInt32(50), dbus.UInt32(8)])
    demo.event("network", "connect-failed", name="Home", failure={"kind": "wrong-password"})
    calls = [str(c[1]) for c in device.GetCalls()]
    assert "Disconnect" in calls, calls

    # A joined, then a lost, connection.
    device.UpdateProperties(NM + ".Device", {"State": dbus.UInt32(100)})
    demo.wait("connected", lambda d: d.state["network"]["wifi_link"] == "connected")
    device.UpdateProperties(NM + ".Device", {"State": dbus.UInt32(30)})
    demo.wait("lost", lambda d: d.state["network"]["wifi_link"] == "lost")
    demo.event("network", "lost", device="wlan0")

    manager.AddProperty(NM, "ConnectivityCheckEnabled", True)
    manager.UpdateProperties(NM, {"Connectivity": dbus.UInt32(2)})
    demo.wait("portal", lambda d: d.state["network"]["internet"] == "portal")
    demo.event("network", "portal")

    demo.send("network", "radios", on=False)
    demo.wait("radios off", lambda d: d.state["network"]["radios_off"])

    child.kill()
    child.wait()
    demo.wait("NetworkManager gone", lambda d: d.state["network"]["available"] is False)
    child, _ = mock("networkmanager", NM)
    demo.wait("NetworkManager back", lambda d: d.state["network"]["available"])
    child.kill()


def test_bluetooth(demo):
    demo.wait("unavailable without BlueZ", lambda d: d.state["bluetooth"]["available"] is False)
    child, b = mock("bluez5", "org.bluez")
    root = b.get_object("org.bluez", "/")
    dbus.Interface(root, "org.bluez.Mock").AddAdapter("hci0", "pc")
    demo.wait("adapter", lambda d: d.state["bluetooth"]["available"])
    bluez = dbus.Interface(root, "org.bluez.Mock")
    bluez.AddDevice("hci0", "AA:BB:CC:00:11:22", "Buds")
    address = "AA:BB:CC:00:11:22"
    device = dbus.Interface(b.get_object("org.bluez", "/org/bluez/hci0/dev_AA_BB_CC_00_11_22"), MOCK)
    device.UpdateProperties("org.bluez.Device1", {"Name": "Buds", "Icon": "audio-headset"})
    found = demo.wait("device", lambda d: d.state["bluetooth"]["devices"][0])
    assert found["name"] == "Buds" and found["kind"] == "headset" and found["battery"] is None, found
    # The stock mock's Connect does not change the property; ours does.
    device.AddMethod("org.bluez.Device1", "Connect", "", "",
                     "self.UpdateProperties('org.bluez.Device1', {'Connected': dbus.Boolean(True)})")
    demo.send("bluetooth", "pair", address=address)
    demo.event("bluetooth", "paired", address=address)
    demo.wait("connected", lambda d: d.state["bluetooth"]["devices"][0]["connected"])
    demo.event("bluetooth", "connected", address=address)
    device.AddProperty("org.bluez.Battery1", "Percentage", dbus.Byte(70))
    device.UpdateProperties("org.bluez.Battery1", {"Percentage": dbus.Byte(70)})
    demo.wait("battery", lambda d: d.state["bluetooth"]["devices"][0]["battery"] == 70)

    # The pairing agent answers BlueZ with what the user says.
    agent_owner = None
    for name in b.list_names():
        if name.startswith(":"):
            try:
                agent = dbus.Interface(b.get_object(name, "/org/nexus/system/agent", introspect=False), "org.bluez.Agent1")
                agent.get_dbus_method("Cancel")(timeout=1)
                agent_owner = name
                break
            except dbus.exceptions.DBusException:
                pass
    assert agent_owner, "no pairing agent registered"
    ask = subprocess.Popen(
        ["dbus-send", "--system", "--print-reply", f"--dest={agent_owner}", "/org/nexus/system/agent",
         "org.bluez.Agent1.RequestConfirmation",
         "objpath:/org/bluez/hci0/dev_AA_BB_CC_00_11_22", "uint32:123456"],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
    )
    prompt = demo.event("bluetooth", "prompt", address=address)
    assert prompt["question"] == {"kind": "confirm", "passkey": 123456}, prompt
    demo.send("bluetooth", "answer", id=prompt["id"], accept=False)
    reply = ask.communicate(timeout=10)[0]
    assert "org.bluez.Error.Rejected" in reply, reply

    demo.send("bluetooth", "discover", on=True)
    demo.wait("discovering", lambda d: d.state["bluetooth"]["discovering"])
    demo.send("bluetooth", "discover", on=False)
    demo.wait("stopped", lambda d: not d.state["bluetooth"]["discovering"])
    demo.send("bluetooth", "remove", address=address)
    demo.wait("removed", lambda d: d.state["bluetooth"]["devices"] == [])
    demo.send("bluetooth", "power", on=False)
    demo.wait("off", lambda d: not d.state["bluetooth"]["powered"])
    child.kill()
    demo.wait("BlueZ gone", lambda d: d.state["bluetooth"]["available"] is False)


def test_power(demo):
    demo.wait("unavailable without UPower", lambda d: d.state["power"]["available"] is False)
    child, b = mock("upower", "org.freedesktop.UPower", '{"OnBattery": true, "LidIsPresent": true}')
    ppd, _ = mock("power_profiles_daemon", "net.hadess.PowerProfiles")
    logind, lb = mock("logind", "org.freedesktop.login1")
    up = dbus.Interface(b.get_object("org.freedesktop.UPower", "/org/freedesktop/UPower"), MOCK)
    battery = up.AddDischargingBattery("BAT0", "Main", 55.0, 3600)
    up.SetupDisplayDevice(2, 2, 55.0, 27.5, 50.0, 10.0, 3600, 0, True, "battery-good", 1)
    dbus.Interface(b.get_object("org.freedesktop.UPower", battery), MOCK).AddProperty(
        "org.freedesktop.UPower.Device", "Capacity", dbus.Double(91.0))
    # The mock signals nothing for a new property; make the service look again.
    up.UpdateProperties("org.freedesktop.UPower", {"OnBattery": False})
    up.UpdateProperties("org.freedesktop.UPower", {"OnBattery": True})
    state = demo.wait("battery", lambda d: d.state["power"]["battery"] and d.state["power"]["battery"]["health_percent"] == 91 and d.state["power"])
    assert state["battery"]["percent"] == 55 and state["battery"]["seconds_to_empty"] == 3600, state
    assert state["on_battery"] and state["lid_closed"] is False, state
    assert state["brightness"] == 50 and state["battery"]["charge_limit"] == 80, state
    assert state["keyboard_light"] == [1, 3], state
    demo.wait("profiles", lambda d: "power-saver" in d.state["power"]["profiles"])

    display = dbus.Interface(b.get_object("org.freedesktop.UPower", "/org/freedesktop/UPower/devices/DisplayDevice"), dbus.PROPERTIES_IFACE)
    for percent, level in ((19.0, "low"), (9.0, "very-low"), (4.0, "critical")):
        display.Set("org.freedesktop.UPower.Device", "Percentage", dbus.Double(percent))
        demo.event("power", "warning", level=level)
    demo.send("power", "set-profile", profile="power-saver")
    demo.wait("saver", lambda d: d.state["power"]["profile"] == "power-saver")
    up.UpdateProperties("org.freedesktop.UPower", {"OnBattery": False})
    demo.event("power", "charger-in")

    session = dbus.Interface(lb.get_object("org.freedesktop.login1", "/org/freedesktop/login1"), MOCK)
    session.AddObject("/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session", {}, [("SetBrightness", "ssu", "", "")])
    demo.send("power", "set-brightness", percent=20)
    auto = dbus.Interface(lb.get_object("org.freedesktop.login1", "/org/freedesktop/login1/session/auto"), MOCK)
    calls = []
    for _ in range(50):
        calls = [c for c in auto.GetCalls() if c[1] == "SetBrightness"]
        if calls:
            break
        time.sleep(0.1)
    assert calls and list(calls[0][2]) == ["backlight", "intel_backlight", 51], calls
    for process in (child, ppd, logind):
        process.kill()
    demo.wait("UPower gone", lambda d: d.state["power"]["available"] is False)


def test_media(demo):
    art = WORK / "cover art.png"
    art.write_bytes(b"\x89PNG\r\n\x1a\n" + bytes(100))
    demo.wait("no players", lambda d: d.state["media"]["players"] == [])
    one = start(sys.executable, str(HERE / "fake_player.py"), "one", "First", art.as_uri().replace(" ", "%20"))
    player = demo.wait("player", lambda d: d.state["media"]["players"][0])
    assert (player["title"], player["artist"], player["length_us"]) == ("First", "A, B", 200_000_000), player
    demo.wait("cover", lambda d: d.state["media"]["players"][0]["cover"] == 108)
    two = start(sys.executable, str(HERE / "fake_player.py"), "two", "Second", "file:///dev/zero")
    demo.wait("two players", lambda d: len(d.state["media"]["players"]) == 2)
    demo.send("media", "select", id="org.mpris.MediaPlayer2.two")
    demo.wait("chosen", lambda d: d.state["media"]["active"] == "org.mpris.MediaPlayer2.two")
    active = lambda d: next(p for p in d.state["media"]["players"] if p["id"] == d.state["media"]["active"])
    demo.send("media", "play-pause")
    demo.wait("playing", lambda d: active(d)["status"] == "playing")
    demo.send("media", "next")
    demo.wait("next", lambda d: active(d)["title"] == "Next song")
    demo.send("media", "seek", position_us=90_000_000)
    demo.wait("seek", lambda d: active(d)["position_us"] >= 90_000_000)
    demo.send("media", "shuffle", on=True)
    demo.wait("shuffle", lambda d: active(d)["shuffle"] is True)
    demo.send("media", "repeat", mode="track")
    demo.wait("repeat", lambda d: active(d)["repeat"] == "track")
    assert active(demo)["cover"] is None, "a device file is not a cover"
    one.kill()
    two.kill()
    demo.wait("players gone", lambda d: d.state["media"]["players"] == [])


def pactl(*args):
    return subprocess.run(["pactl", *args], check=True, capture_output=True, text=True).stdout.strip()


def start_pipewire():
    for program in ("pipewire", "wireplumber", "pipewire-pulse"):
        start(program)
        time.sleep(0.7)
    for _ in range(100):
        if subprocess.run(["pactl", "info"], capture_output=True).returncode == 0:
            return
        time.sleep(0.1)
    raise RuntimeError("no sound server")


def null_sink(name, extra=""):
    # Without always-process an idle virtual sink ignores volume changes.
    pactl("load-module", "module-null-sink", f"sink_name={name}", f"sink_properties=node.always-process=true {extra}".strip())


def recorded_peak(monitor, action, seconds=2.0):
    """The loudest sample heard on a monitor while `action` runs."""
    path = WORK / "heard.raw"
    with open(path, "wb") as out:
        rec = subprocess.Popen(["parec", "-d", monitor, "--format=s16le", "--channels=1", "--rate=24000", "--latency-msec=20"], stdout=out)
        time.sleep(0.5)
        action()
        time.sleep(seconds)
        rec.terminate()
        rec.wait()
    data = path.read_bytes()
    values = struct.unpack(f"<{len(data) // 2}h", data[: len(data) // 2 * 2])
    return max((abs(v) for v in values), default=0) / 32768


def test_audio(demo):
    demo.wait("unavailable without a sound server", lambda d: d.state["audio"]["available"] is False, 15)
    start_pipewire()
    null_sink("speakers")
    pactl("set-default-sink", "speakers")
    demo.wait("sound server", lambda d: d.state["audio"]["available"], 20)
    output = lambda d, name: next(o for o in d.state["audio"]["outputs"] if o["name"] == name)
    demo.wait("speakers", lambda d: output(d, "speakers")["default"])
    demo.send("audio", "set-volume", target={"output": "speakers"}, percent=40)
    demo.wait("volume", lambda d: output(d, "speakers")["volume"] == 40)
    assert "40%" in pactl("get-sink-volume", "speakers")
    demo.send("audio", "step", input=False, delta=5)
    demo.wait("step", lambda d: output(d, "speakers")["volume"] == 45)
    demo.send("audio", "toggle-mute", input=False)
    demo.wait("mute", lambda d: output(d, "speakers")["muted"])
    demo.send("audio", "toggle-mute", input=False)
    demo.wait("unmute", lambda d: not output(d, "speakers")["muted"])

    tone = WORK / "tone.raw"
    tone.write_bytes(struct.pack("<2400h", *(([12000] * 12 + [-12000] * 12) * 100)) * 300)  # 1 kHz
    play = subprocess.Popen(["pacat", "--playback", "--format=s16le", "--channels=1", "--rate=24000", "--client-name=Tone", str(tone)])
    children.append(play)
    app = demo.wait("app", lambda d: next(a for a in d.state["audio"]["apps"] if a["name"] == "Tone"))
    assert app["output"] == "speakers", app
    demo.send("audio", "set-volume", target={"app": app["index"]}, percent=70)
    demo.wait("app volume", lambda d: d.state["audio"]["apps"][0]["volume"] == 70)
    # The monitor hears the output's volume too: turn it up, so that the tone
    # (0.37 of full scale, the app at 70 %) reads about 0.13.
    demo.send("audio", "set-volume", target={"output": "speakers"}, percent=100)
    demo.send("audio", "meter", on=True, input=False)
    peaks = [demo.event("audio", "level")["peak"] for _ in range(50)]
    assert 0.08 < max(peaks) < 0.25, peaks
    print(f"   meter peak with a playing tone: {max(peaks):.3f}")
    demo.send("audio", "meter", on=False, input=False)
    time.sleep(0.5)
    while demo.pump(0.2):
        pass
    demo.events.clear()
    time.sleep(0.5)
    while demo.pump(0.2):
        pass
    assert not [e for e in demo.events if e[1].get("type") == "level"], "meter still running"

    # Headphones connect: switch to them; the player follows its command.
    null_sink("phones", "device.form_factor=headphone")
    event = demo.event("audio", "headphones", name="phones")
    assert event["switched"] and event["kind"] == "headphones", event
    demo.wait("switched", lambda d: output(d, "phones")["default"])
    demo.send("audio", "move-process", pid=play.pid, output="speakers")
    demo.wait("moved", lambda d: d.state["audio"]["apps"][0]["output"] == "speakers")
    demo.send("audio", "move-app", app=demo.state["audio"]["apps"][0]["index"], output="phones")
    demo.wait("moved back", lambda d: d.state["audio"]["apps"][0]["output"] == "phones")
    # Switching away is remembered: not switched to again.
    demo.send("audio", "set-default", target={"output": "speakers"})
    demo.wait("chosen", lambda d: output(d, "speakers")["default"])
    module = next(line.split()[0] for line in pactl("list", "modules", "short").splitlines() if "sink_name=phones" in line)
    pactl("unload-module", module)
    demo.wait("phones gone", lambda d: len(d.state["audio"]["outputs"]) == 1)
    null_sink("phones", "device.form_factor=headphone")
    event = demo.event("audio", "headphones", name="phones")
    assert not event["switched"], event
    play.kill()
    demo.wait("no apps", lambda d: d.state["audio"]["apps"] == [])
    assert not demo.state["audio"]["recording"]


def sound_message(demo, key, event=None, timeout=10):
    return demo.message(
        f"sound {key} {event}",
        lambda m: m.get("svc") == "sounds"
        and ("error" in m or (key in m and event in (None, m.get(key), m.get("cue")))),
        timeout,
    )


def quiet(demo, seconds=1.0):
    """Every sound line that arrives in the next moments."""
    end = time.time() + seconds
    lines = []
    while time.time() < end:
        m = demo.pump(0.1)
        if m and m.get("svc") == "sounds":
            lines.append(m)
    return lines


def test_sounds(demo):
    demo.send("audio", "set-default", target={"output": "speakers"})
    demo.send("audio", "set-volume", target={"output": "speakers"}, percent=100)
    time.sleep(1)
    for event in ("notification", "error", "trash-move", "screenshot"):
        def play():
            demo.send("sounds", "play", event=event)

        peak = recorded_peak("speakers.monitor", play)
        done = sound_message(demo, "played", event)
        assert "error" not in done, done
        assert 0.01 < peak < 0.8, (event, peak)
        print(f"   sound {event}: heard peak {peak:.3f}, first samples sent after {done['start_ms']:.1f} ms")
    demo.send("sounds", "play", event="notification", dnd=True)
    silent = sound_message(demo, "decision", "notification")
    assert silent["decision"] == "Silent", silent
    demo.send("sounds", "play", event="window-open", dnd=False)
    assert sound_message(demo, "decision", "window-open")["decision"] == "Silent"
    time.sleep(6)
    assert "NexusOS sounds" not in pactl("list", "clients"), "the player kept its connection"
    startup_choices(demo)


def startup_choices(demo):
    """Choose each start-up sound, restart the player, the same one plays."""
    demo.send("sounds", "variants", event="startup")
    variants = sound_message(demo, "variants")["variants"]
    names = [v["name"] for v in variants]
    assert names == ["Dawn", "Ring", "Drop", "Veena", "Tap", "Sunrise", "Sparkle", "Ring in glass"], names

    def startup(wanted):
        fresh = Demo(f"{BIN}/nexus-system-demo", ["sounds"], env=demo_env, log=WORK / "startup.jsonl")
        try:
            def play():
                fresh.send("sounds", "play", event="startup")

            peak = recorded_peak("speakers.monitor", play, 1.5)
            asked = sound_message(fresh, "call_ms")["call_ms"]
            playing = sound_message(fresh, "playing")["playing"]
            start = sound_message(fresh, "played")["start_ms"]
            assert playing == wanted and peak > 0.01, (playing, wanted, peak)
            return asked, start, peak
        finally:
            fresh.close()

    for variant in variants:
        demo.send("sounds", "choose", event="startup", variant=variant["id"])
        sound_message(demo, "chosen")
        asked, start, peak = startup(variant["file"])
        print(f"   start-up {variant['name']:13}: call {asked:.2f} ms, first samples {start:.0f} ms, peak {peak:.3f}")
    demo.send("sounds", "choose", event="startup", file="/nowhere/mine.ogg")
    sound_message(demo, "chosen")
    startup(variants[0]["file"])
    demo.send("sounds", "preview", event="startup", variant="startup-tap")
    assert sound_message(demo, "previewed")["ok"]
    demo.send("sounds", "choose", event="startup", variant="system-ready")
    assert sound_message(demo, "chosen")["chosen"] == "theme"


def test_triggers(demo):
    """System events make their sounds by themselves."""
    # A volume step clicks on the output that changed, at its new loudness.
    demo.send("audio", "set-volume", target={"output": "speakers"}, percent=60)
    time.sleep(1)
    quiet(demo)
    peaks = {}
    for percent, delta in ((100, 40), (50, -50)):
        def step():
            demo.send("audio", "step", input=False, delta=delta)

        peaks[percent] = recorded_peak("speakers.monitor", step)
        cue = sound_message(demo, "playing")
        assert cue["cue"] == "volume-change" and cue["output"] == "speakers", cue
        sound_message(demo, "played", "volume-change")
    assert peaks[100] > peaks[50] > 0, peaks
    print(f"   volume click heard at 100 %: {peaks[100]:.3f}, at 50 %: {peaks[50]:.3f}")
    # A held key: one step every 30 ms.
    begin = time.time()
    for _ in range(30):
        demo.send("audio", "step", input=False, delta=1)
        time.sleep(0.03)
    held = time.time() - begin
    lines = quiet(demo, 2)
    clicks = [m for m in lines if m.get("cue") == "volume-change" and "playing" in m]
    assert 3 <= len(clicks) <= held / 0.15 + 1, (len(clicks), held)
    print(f"   held volume key: 30 steps in {held:.2f} s made {len(clicks)} clicks")

    def cues(seconds=1.5):
        return [m["cue"] for m in quiet(demo, seconds) if "cue" in m]

    # Plugged in at login: no sound. Then each change sounds once.
    child, b = mock("upower", "org.freedesktop.UPower", '{"OnBattery": false}')
    up = dbus.Interface(b.get_object("org.freedesktop.UPower", "/org/freedesktop/UPower"), MOCK)
    demo.wait("power", lambda d: d.state["power"]["available"])
    assert cues(2) == [], "a sound at login"
    up.UpdateProperties("org.freedesktop.UPower", {"OnBattery": True})
    assert cues() == ["charger-out"]
    up.UpdateProperties("org.freedesktop.UPower", {"OnBattery": True})
    assert cues() == []
    up.UpdateProperties("org.freedesktop.UPower", {"OnBattery": False})
    assert cues() == ["charger-in"]

    # Each battery threshold once, however often the level is reported.
    up.UpdateProperties("org.freedesktop.UPower", {"OnBattery": True})
    cues()
    up.AddDischargingBattery("BAT0", "Main", 50.0, 3600)
    up.SetupDisplayDevice(2, 2, 50.0, 25.0, 50.0, 10.0, 3600, 0, True, "battery-good", 1)
    time.sleep(1)
    cues(0.5)
    display = dbus.Interface(
        b.get_object("org.freedesktop.UPower", "/org/freedesktop/UPower/devices/DisplayDevice"),
        dbus.PROPERTIES_IFACE)
    heard = []
    for percent in (20.0, 19.0, 18.0, 21.0, 19.0, 10.0, 9.0, 5.0, 4.0, 3.0):
        display.Set("org.freedesktop.UPower.Device", "Percentage", dbus.Double(percent))
        heard += cues(0.8)
    assert heard == ["battery-low", "battery-critical", "battery-critical"], heard
    print(f"   battery 20 to 3 %: {heard}")
    child.kill()


def test_idle(demo):
    # Every service running against live (fake) programs, nothing changing.
    if not demo.state.get("audio", {}).get("available"):
        start_pipewire()
    nm, _ = mock("networkmanager", NM)
    bz, b = mock("bluez5", "org.bluez")
    dbus.Interface(b.get_object("org.bluez", "/"), "org.bluez.Mock").AddAdapter("hci0", "pc")
    up, _ = mock("upower", "org.freedesktop.UPower")
    for svc in ("network", "bluetooth", "power", "audio"):
        demo.wait(svc, lambda d: d.state[svc]["available"])
    time.sleep(8)
    result = usage(demo.proc.pid, 30)
    print(f"   idle: {result}")
    assert result["wakeups"] <= 3, result
    for process in (nm, bz, up):
        process.kill()


def main():
    runtime = WORK / "run"
    runtime.mkdir(mode=0o700)
    os.environ.update(XDG_RUNTIME_DIR=str(runtime), XDG_STATE_HOME=str(WORK / "state"), HOME=str(WORK), LANG="C.UTF-8")
    os.environ["DBUS_SYSTEM_BUS_ADDRESS"] = bus("system")
    os.environ["DBUS_SESSION_BUS_ADDRESS"] = bus("session")
    sysfs = WORK / "sys"
    for path, value in {
        "class/backlight/intel_backlight/type": "raw",
        "class/backlight/intel_backlight/brightness": "128",
        "class/backlight/intel_backlight/max_brightness": "255",
        "class/leds/x::kbd_backlight/brightness": "1",
        "class/leds/x::kbd_backlight/max_brightness": "3",
        "class/power_supply/BAT0/charge_control_end_threshold": "80",
    }.items():
        (sysfs / path).parent.mkdir(parents=True, exist_ok=True)
        (sysfs / path).write_text(value)
    env = dict(os.environ, NEXUS_SYSFS=str(sysfs), NEXUS_SOUNDS=str(SRC / "assets/sounds"))
    demo_env.update(env)
    wanted = sys.argv[1:] or ["network", "bluetooth", "power", "media", "audio", "sounds", "triggers", "idle"]
    failed = []
    demo = Demo(f"{BIN}/nexus-system-demo", [], env=env, log=WORK / "demo.jsonl")
    try:
        for name in wanted:
            try:
                globals()[f"test_{name}"](demo)
                print(f"ok   {name}")
            except Exception:
                traceback.print_exc()
                print(f"FAIL {name}")
                failed.append(name)
            # A failed test must not leave its fake service to the next one.
            while MOCKS:
                child = MOCKS.pop()
                child.kill()
                child.wait()
            assert demo.proc.poll() is None, "the demo died"
    finally:
        demo.close()
        for child in children:
            child.kill()
        if failed:
            for log in [*WORK.glob("demo.jsonl"), *WORK.glob("python*.log")]:
                print(f"--- {log.name}")
                print(log.read_text()[-int(os.environ.get("NEXUS_LOG_TAIL", "1500")):])
    print(f"{len(wanted) - len(failed)} passed, {len(failed)} failed")
    return 1 if failed else 0


sys.exit(main())
