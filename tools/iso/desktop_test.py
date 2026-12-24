"""The desktop, end to end, in QEMU. Started by test-desktop.sh.

Drives the live ISO like a person would (QMP keys and a USB tablet, screen
dumps) and looks inside with the installer tests' guest agent (vmlib.py).
"""
import json, os, shutil, subprocess, sys, tempfile, threading, time, socket

from qemu_boot import Qmp, read_ppm, write_png, close, GREEN
from vmlib import AGENT, WANT, VM, credential

# The default wallpaper ("confluence") under the top bar: its light corner and
# the middle of its right and upper left edges.
WALLPAPER, LIGHT = (0x41, 0x7A, 0x68), (0xD5, 0xE4, 0xDF)
BAR, TOP = 60, 40
# Dark, as a new system starts: the bars and the surface of panels.
DARK_BAR, PANEL, TOAST = (0x0B, 0x19, 0x15), (0x14, 0x21, 0x1C), (0x1B, 0x2C, 0x26)
# The task bar's layout (crates/nexus-shell/src/bar.rs). Only installed pins
# have a button: Files, the terminal and Firefox.
BUTTON, SEARCH, GAP = 46, 150, 4
# Mozilla's package: the window's app_id.
FIREFOX = "firefox"
# The terminal pin: ours when the image has it, else foot. Set once booted.
TERMINAL = "foot"
FILES, CALC = "org.nexusos.Files", "org.nexusos.Calculator"
PINNED = [TERMINAL, FIREFOX]


class Desktop(VM):
    """vmlib's VM with two monitors, a tablet and, if asked, virtio 3D."""

    def __init__(self, out, iso, gl, payload=None):
        os.makedirs(out, exist_ok=True)
        self.out, self.name, self.gl = out, "desktop", gl
        self.serial = os.path.join(out, "serial.log")
        self.run = tempfile.mkdtemp(prefix="nx")
        sock = {k: os.path.join(self.run, k) for k in ("qmp", "agent")}
        video = ["-display", "egl-headless", "-device", "virtio-vga-gl,id=video0,max_outputs=2"] if gl \
            else ["-display", "none", "-device", "virtio-vga,id=video0,max_outputs=2"]
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "4", "-m", "2048",
               "-machine", "q35", "-vga", "none", *video,
               "-device", "qemu-xhci", "-device", "usb-tablet",
               "-serial", f"file:{self.serial}", "-qmp", f"unix:{sock['qmp']},server=on,wait=off",
               "-rtc", "base=localtime", "-no-reboot", "-cdrom", iso, "-boot", "d",
               "-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0",
               "-device", "virtio-serial-pci",
               "-chardev", f"socket,id=agent,path={sock['agent']},server=on,wait=off",
               "-device", "virtserialport,chardev=agent,name=nx",
               "-smbios", credential("systemd.extra-unit.nx-agent.service", AGENT),
               "-smbios", credential("systemd.unit-dropin.multi-user.target", WANT)]
        if payload:
            cmd += ["-fsdev", f"local,id=p,path={payload},security_model=none,readonly=on",
                    "-device", "virtio-9p-pci,fsdev=p,mount_tag=nxp"]
        self.errors = open(os.path.join(out, "qemu.log"), "w")
        self.proc = subprocess.Popen(cmd, stderr=self.errors)
        self.qmp = Qmp(sock["qmp"])
        self.agent = socket.socket(socket.AF_UNIX)
        self.agent.connect(sock["agent"])
        self.buffer = b""
        self.started = time.monotonic()

    # -- input -------------------------------------------------------------
    def move(self, x, y, w, h):
        self.qmp.cmd("input-send-event", events=[
            {"type": "abs", "data": {"axis": "x", "value": int((x + 0.5) * 32767 / w)}},
            {"type": "abs", "data": {"axis": "y", "value": int((y + 0.5) * 32767 / h)}}])
        time.sleep(0.15)

    def click(self, x, y, w=1280, h=800):
        # The guest drops an absolute position equal to the last one, so a
        # restarted compositor would never hear where we are: move there anew.
        self.move(x - 3, y, w, h)
        self.move(x, y, w, h)
        for down in (True, False):
            self.qmp.cmd("input-send-event", events=[{"type": "btn", "data": {"down": down, "button": "left"}}])
            time.sleep(0.08)

    # -- the guest ---------------------------------------------------------
    def shot(self, name):
        if not self.gl:
            super().shot(name)

    def nexus(self, command):
        """`nexus-msg` as the person at the screen."""
        script = ("u=$(id -u live); s=$(ls /run/user/$u/nexus-wayland-*.sock | tail -1); "
                  f"runuser -u live -- env NEXUS_SOCKET=$s nexus-msg {command}")
        status, text = self.sh(script)
        try:
            return json.loads(text.strip().splitlines()[-1])
        except (ValueError, IndexError):
            return {"reply": "error", "status": status, "text": text}

    def windows(self):
        return self.nexus("windows").get("windows", [])

    def outputs(self):
        return self.nexus("outputs").get("outputs", [])

    def stats(self):
        return self.nexus("stats").get("stats", {})

    def pid(self, name):
        return self.sh(f"pgrep -x {name} | head -1")[1].strip()


def until(test, limit=30, step=0.4):
    end = time.monotonic() + limit
    while True:
        value = test()
        if value or time.monotonic() > end:
            return value
        time.sleep(step)


def pixel(picture, x, y):
    w, _, rgb = picture
    i = (y * w + x) * 3
    return tuple(rgb[i:i + 3])


def classify(picture):
    """What a screen dump shows: black, splash, intro, desktop or other."""
    w, h, rgb = picture
    step = max(1, w * h // 4000) * 3
    bright = max(max(rgb[i:i + 3]) for i in range(0, len(rgb) - 2, step))
    if bright < 16:
        return "black"
    corners = [pixel(picture, 0, 0), pixel(picture, w - 1, 0), pixel(picture, w - 1, h // 2)]
    bar = pixel(picture, 3, h - BAR // 2)
    wall = [(pixel(picture, w - 1, TOP + 5), LIGHT), (pixel(picture, w - 1, h // 2), WALLPAPER),
            (pixel(picture, 2, TOP + 5), WALLPAPER)]
    # The bars have the splash's colour; the wallpaper between them tells them apart.
    if all(close(c, want) for c, want in wall) and close(bar, DARK_BAR):
        return "desktop"
    # The top bar has the splash's colour too, so also look at a place the
    # opening wallpaper reaches early (outside the mark).
    if all(close(c, GREEN) for c in corners) and close(pixel(picture, w // 2, h // 2 - 150), GREEN):
        return "splash"
    if any(close(c, GREEN) for c in corners) or any(close(c, want) for c, want in wall):
        return "intro"
    return "other"


def ring_seen(picture):
    """The light ring in the middle of the screen, as the opening begins."""
    w, h, _ = picture
    light = sum(min(pixel(picture, x, y)) > 200
                for x in range(w // 2 - 120, w // 2 + 120, 3) for y in range(h // 2 - 120, h // 2 + 120, 3))
    return light > 60


def bar_button(app, w, h):
    n = len(PINNED)
    start = BUTTON + 2
    width = start + n * (BUTTON + GAP) + SEARCH + GAP
    left = (w - width) / 2
    x = left + start + SEARCH + 2 * GAP + PINNED.index(app) * (BUTTON + GAP)
    return int(x + BUTTON / 2), h - BAR // 2


class Report:
    def __init__(self, blind=False):
        # QEMU cannot take pictures of a 3D scanout ("no surface").
        self.blind = blind
        self.failed = []
        self.facts = []

    def seen(self, name, test):
        """A check that needs a picture of the screen; `test` gives (ok, detail)."""
        if self.blind:
            print(f"  [skip] {name}  (no picture of the screen in this mode)", flush=True)
            return
        self.check(name, *test())

    def check(self, name, ok, detail=""):
        print(f"  [{'ok' if ok else 'FAIL'}] {name}{'  (' + str(detail) + ')' if detail != '' else ''}", flush=True)
        if not ok:
            self.failed.append(name)
        return ok

    def fact(self, text):
        print(f"  {text}", flush=True)


def watch_boot(vm, report):
    """Screen dumps as fast as QEMU gives them, from power-on to the desktop."""
    seen, saved, last_kind, desktop_since = [], {}, None, None
    ring = menu = None
    ppm = os.path.join(vm.run, "boot.ppm")
    end = time.monotonic() + 120
    while time.monotonic() < end and vm.proc.poll() is None:
        try:
            vm.qmp.cmd("screendump", filename=ppm)
            picture = read_ppm(ppm)
            kind = classify(picture)
        except (OSError, ValueError, IndexError):
            continue
        now = time.monotonic() - vm.started
        seen.append((now, kind, picture[0], picture[1]))
        if kind != last_kind or (kind == "intro" and len([k for k in saved if k.startswith("intro")]) < 40):
            label = f"{kind}-{sum(1 for k in saved if k.startswith(kind)):02d}"
            write_png(os.path.join(vm.out, f"boot-{label}.png"), *picture)
            saved[label] = now
        if menu is None and now > 3:
            w, h, _ = picture
            menu = sum(min(pixel(picture, x, y)) > 150 for x in range(0, w, 2) for y in range(0, h, 2))
            write_png(os.path.join(vm.out, "boot-menu.png"), *picture)
        if kind == "intro" and ring is None:
            ring = ring_seen(picture)
        last_kind = kind
        if kind == "desktop":
            desktop_since = desktop_since or now
            if now - desktop_since > 3:
                break
        else:
            desktop_since = None
    with open(os.path.join(vm.out, "boot-frames.txt"), "w") as f:
        f.writelines(f"{t:.3f} {k} {w}x{h}\n" for t, k, w, h in seen)
    kinds = [k for _, k, _, _ in seen]
    report.fact(f"boot: {len(seen)} screen dumps, "
                + ", ".join(f"{k} {kinds.count(k)}" for k in ("splash", "intro", "desktop", "black", "other")))
    report.check("the desktop appears", "desktop" in kinds)
    # The console is green too, so an empty text mode screen before the splash
    # looks like it. The splash has the desktop's size.
    final = next(((w, h) for _, k, w, h in seen if k == "desktop"), None)
    first = next((i for i, (_, k, w, h) in enumerate(seen) if k == "splash" and (w, h) == final), None)
    if first is not None:
        between = seen[first:kinds.index("desktop") + 1]
        bad = [(round(t, 2), k, f"{w}x{h}") for t, k, w, h in between if k in ("black", "other")]
        report.check("no black or foreign frame between splash and desktop", not bad, bad[:6] if bad else
                     f"{len(between)} dumps checked")
        report.check("the boot animation is seen", "intro" in kinds, f"{kinds.count('intro')} dumps")
        report.check("the ring is there as the desktop opens", ring is True)
        report.check("the boot menu shows 3 s after power-on", menu and menu > 150, f"{menu} light pixels")
    else:
        report.check("the boot splash is seen", "splash" in kinds)


def main(iso, out, *options):
    gl = "--gl" in options
    payload = next((o.split("=", 1)[1] for o in options if o.startswith("--bins=")), None)
    shutil.rmtree(out, ignore_errors=True)
    os.makedirs(out)
    report = Report("--gl" in options)
    print(f"== desktop ({'virtio 3D' if gl else 'software rendering'}): {iso}")
    with Desktop(out, iso, gl, payload) as vm:
        try:
            run(vm, report, payload, "--boot" in options)
        except (TimeoutError, ConnectionError, RuntimeError) as err:
            report.check("the test ran to its end", False, err)
        try:
            vm.shot("last")
            _, journal = vm.sh("journalctl -b -o short-monotonic --no-pager | grep -iE "
                               "'nexus|greetd|plymouth|logind|drm'")
            with open(os.path.join(out, "journal.log"), "w") as f:
                f.write(journal + "\n")
        except (TimeoutError, ConnectionError, OSError) as err:
            report.fact(f"no journal: {err}")
    passed = not report.failed
    print(f"{'PASS' if passed else 'FAIL'} desktop  (screens and logs: {out})")
    return 0 if passed else 1


def window_buttons(vm, report, w, h):
    """Firefox draws its own title bar: all three buttons must be there and work."""
    def fox():
        return next((x for x in vm.windows() if x["app_id"] == FIREFOX), {})

    def button(from_right):
        r = fox().get("rect", {})
        if r:
            vm.click(r["x"] + r["w"] - from_right, r["y"] + 22, w, h)

    if not fox():
        report.check("Firefox has window buttons", False, "no Firefox window")
        return
    if fox()["state"] != "maximized":
        button(59)
        report.check("Firefox maximize button maximizes",
                     until(lambda: fox().get("state") == "maximized", 10), fox().get("state"))
    else:
        report.check("Firefox maximize button maximizes (opened maximized)", True)
    time.sleep(1.5)
    vm.shot("04-firefox-maximized")
    # A new Firefox profile first shows its terms of use over the window, and
    # its buttons stay off until a person accepts. A test must not accept them.
    r = fox().get("rect", {})
    if r and max(pixel(vm.screen(), r["x"] + 400, r["y"] + 22)) < 120:
        report.fact("SKIPPED: Firefox window buttons by click: its terms of use screen is up")
        return
    button(59)
    report.check("Firefox restore button restores",
                 until(lambda: fox().get("state") != "maximized", 10), fox().get("state"))
    time.sleep(1.5)
    button(96)
    report.check("Firefox minimize button minimizes", until(lambda: fox().get("minimized"), 10))
    time.sleep(1)
    vm.click(*bar_button(FIREFOX, w, h), w, h)
    report.check("the task button brings Firefox back",
                 until(lambda: fox().get("minimized") is False, 10))
    time.sleep(1)


def as_user(vm, command):
    script = ("u=$(id -u live); runuser -u live -- env XDG_RUNTIME_DIR=/run/user/$u "
              f"DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$u/bus {command}")
    return vm.sh(script)


def shell_surfaces(vm, report, w, h):
    """Start, search, notifications, clipboard and emoji."""
    def shows(x, y, colour):
        return lambda: close(pixel(vm.screen(), x, y), colour)

    def panel(name, x, y, colour=PANEL):
        if not report.blind:
            report.check(name, until(shows(x, y, colour), 15, 1))

    def terminals():
        return [x for x in vm.windows() if x["app_id"] == TERMINAL]

    # Start, from its button; typing finds an app and Enter opens it.
    count = len(terminals())
    start_x = bar_button(PINNED[0], w, h)[0] - (SEARCH + BUTTON + 2 * GAP)
    report.fact(f"Start is clicked at x = {start_x}")
    vm.click(start_x, h - BAR // 2, w, h)
    time.sleep(2)
    panel("the Start button opens Start", w // 2 + 60, h - BAR - 200)
    vm.shot("11-start")
    vm.type("foot" if TERMINAL == "foot" else "terminal")
    time.sleep(1.5)
    vm.shot("12-start-search")
    vm.key("ret")
    report.check("Start opens what is typed", until(lambda: len(terminals()) == count + 1, 20),
                 len(terminals()))
    time.sleep(2)

    # A terminal that writes what it receives to a file.
    vm.type("cat > /tmp/clip\n")
    time.sleep(1)
    vm.key("meta_l", "s")
    time.sleep(1.5)
    vm.type("6*7")
    time.sleep(1.5)
    vm.shot("13-search")
    vm.key("ret")  # copies the result
    time.sleep(1.5)
    vm.key("meta_l", "v")
    time.sleep(1.5)
    vm.shot("14-clipboard")
    vm.key("ret")
    time.sleep(1.5)
    vm.key("ret")
    vm.key("meta_l", "dot")
    time.sleep(2)
    vm.type("grinning face")
    time.sleep(1)
    vm.shot("15-emoji")
    vm.key("ret")
    time.sleep(2)
    vm.key("ret")
    time.sleep(0.5)
    vm.key("ctrl", "d")
    want = "42\n\U0001F600"
    report.check("search calculates, clipboard pastes and the emoji panel types",
                 until(lambda: vm.sh("cat /tmp/clip 2>/dev/null")[1].strip() == want, 10),
                 repr(vm.sh("cat /tmp/clip")[1]))

    # The same bar and Start in both themes, to look at.
    def start_shot(name):
        vm.click(start_x, h - BAR // 2, w, h)
        time.sleep(2.5)
        vm.shot(name)
        vm.key("esc")
        time.sleep(1)

    start_shot("18-dark-start")
    vm.key("meta_l", "s")
    time.sleep(1.5)
    vm.type("dark mode")
    time.sleep(1)
    vm.key("ret")
    time.sleep(3)
    panel("light mode from search, and search closes", 3, h - BAR // 2, GREEN)
    start_shot("19-light-start")
    vm.shot("20-light-bar")
    vm.key("meta_l", "s")
    time.sleep(1.5)
    vm.type("dark mode")
    time.sleep(1)
    vm.key("ret")
    time.sleep(3)

    status, text = as_user(vm, "notify-send -a Test -t 0 'Hello' 'From the desktop test'")
    report.check("notify-send is accepted", status == 0, text.strip())
    time.sleep(2)
    panel("a notification shows", w - 300, h - BAR - 30, TOAST)
    vm.shot("16-toast")
    vm.key("meta_l", "n")
    time.sleep(2)
    vm.shot("17-notifications")
    vm.key("esc")
    for x in vm.windows():
        if x["app_id"] == TERMINAL and x["focused"]:
            vm.nexus(f"close {x['id']}")
    time.sleep(1)


def screen_modes(vm, report):
    """Win+P: the four ways, going back, keeping, and going back by itself."""
    def now():
        return tuple((o["name"], o.get("enabled", True), o.get("mirror_of")) for o in
                     sorted(vm.outputs(), key=lambda o: o["name"]))

    a, b = "Virtual-1", "Virtual-2"
    modes = {
        "this screen only": ((a, True, None), (b, False, None)),
        "duplicate": ((a, True, None), (b, True, a)),
        "extend": ((a, True, None), (b, True, None)),
        "second screen only": ((a, False, None), (b, True, None)),
    }
    order = list(modes)
    held = "extend"

    def choose(name):
        vm.key("meta_l", "p")
        time.sleep(1.5)
        for _ in range((order.index(name) - order.index(held)) % 4):
            vm.key("down")
            time.sleep(0.2)
        vm.key("ret")
        return until(lambda: now() == modes[name], 15)

    for name in ("this screen only", "duplicate", "second screen only"):
        report.check(f"Win+P: {name}", choose(name), now())
        time.sleep(2)
        vm.shot(f"21-{name.replace(' ', '-')}")
        vm.key("esc")
        report.check(f"Win+P: {name} is undone", until(lambda: now() == modes[held], 15), now())
        time.sleep(1.5)
    report.check("Win+P: duplicate again", choose("duplicate"), now())
    started = time.monotonic()
    back = until(lambda: now() == modes[held], 25)
    report.check("an unanswered change goes back by itself", back, f"{time.monotonic() - started:.0f} s")
    time.sleep(1.5)
    report.check("Win+P: this screen only, to keep", choose("this screen only"), now())
    time.sleep(2)
    vm.key("left")
    vm.key("ret")
    held = "this screen only"
    time.sleep(17)
    report.check("a kept change stays", now() == modes[held], now())
    report.check("Win+P: extend", choose("extend"), now())
    time.sleep(2)
    vm.key("left")
    vm.key("ret")
    time.sleep(1.5)


def wired_network(vm, report):
    """NetworkManager's own Ethernet, as the panel and the top bar show it."""
    status, text = vm.sh("nmcli -t -f TYPE,STATE device")
    report.check("NetworkManager's Ethernet is connected", "ethernet:connected" in text, text.strip())
    vm.key("meta_l", "a")
    time.sleep(2.5)
    vm.shot("22-quick-settings")
    vm.key("esc")
    time.sleep(1)


def run(vm, report, payload, boot_only):
    # The agent comes up during the boot we are filming.
    ready = []
    waiter = threading.Thread(target=lambda: ready.append(vm.ready()), daemon=True)
    waiter.start()
    if vm.gl:
        report.seen("splash to desktop without a black frame", None)
    else:
        watch_boot(vm, report)
    waiter.join(150)
    if not ready:
        raise TimeoutError("no guest agent")
    if boot_only:
        return

    if payload:
        # Quick iteration only: new programs on an old image.
        vm.sh("mkdir -p /mnt/p && mount -t 9p -o trans=virtio,ro nxp /mnt/p && "
              "cp --remove-destination /mnt/p/nexus-* /usr/bin/ && systemctl restart greetd", check=True)
        time.sleep(8)

    if vm.gl:
        time.sleep(8)
        w, h = 1280, 800  # virtio-gpu's preferred mode
    else:
        w, h = vm.screen()[:2]
    report.fact(f"screen {w}x{h}")
    report.check("compositor and shell run", until(lambda: vm.pid("nexus-comp") and vm.pid("nexus-shell")))
    global TERMINAL
    if vm.sh("test -x /usr/bin/nexus-terminal")[0] == 0:
        TERMINAL = PINNED[0] = "org.nexusos.Terminal"
    if vm.sh("test -x /usr/bin/nexus-files")[0] == 0:
        PINNED.insert(0, FILES)
    # The live session pins the installer first and Settings last.
    if vm.sh("test -x /usr/bin/nexus-setup")[0] == 0:
        PINNED.insert(0, "org.nexusos.Setup")
        PINNED.append("org.nexusos.Settings")
    time.sleep(3)
    vm.shot("01-desktop")
    _, state = vm.sh("timeout 90 systemctl is-system-running --wait")
    _, failed = vm.sh("systemctl --failed --no-legend --plain")
    report.check("0 failed units", not failed.strip(), failed.strip() or state.strip())
    def bar():
        picture = vm.screen()
        return classify(picture) == "desktop", pixel(picture, 3, h - BAR // 2)

    report.seen("task bar is visible", bar)

    _, mono = vm.sh("journalctl -b -o short-monotonic -t nexus-comp --no-pager | grep -m1 'first frame on screen'")
    _, analyze = vm.sh("systemd-analyze time | head -1")
    seconds = mono.split("]")[0].strip("[ ") if "]" in mono else "?"
    report.fact(f"kernel start to first desktop frame: {seconds} s; {analyze.strip()}")

    def memory(label):
        _, text = vm.sh("awk '/^MemTotal/{t=$2} /^MemAvailable/{a=$2} END{print int((t-a)/1024), int(t/1024)}' /proc/meminfo; "
                        "for p in $(pgrep -x 'nexus-comp|nexus-shell|nexus-session|Xwayland'); do "
                        "echo \"$(cat /proc/$p/comm) $(awk '/^Pss:/{print int($2/1024)}' /proc/$p/smaps_rollup) MiB\"; done")
        lines = text.split("\n")
        used, total = lines[0].split()
        report.fact(f"memory used, {label}: {used} of {total} MiB; " + ", ".join(lines[1:]))
        shell = next((int(x.split()[1]) for x in lines[1:] if x.startswith("nexus-shell ")), None)
        return int(used), shell

    used, shell = memory("idle desktop")
    report.check("nexus-shell is under 40 MiB idle", shell is not None and shell < 40, f"{shell} MiB PSS")
    report.check("the whole system is under 500 MiB idle", used < 500, f"{used} MiB")
    wired_network(vm, report)

    # Terminal from the task bar, by mouse.
    vm.click(*bar_button(TERMINAL, w, h), w, h)
    opened = until(lambda: [x for x in vm.windows() if x["app_id"] == TERMINAL])
    report.check("click opens the terminal", opened)
    time.sleep(2)
    vm.type("echo nexus-$((6*7)) | tee /tmp/typed\n")
    typed = until(lambda: vm.sh("cat /tmp/typed 2>/dev/null")[1].strip() == "nexus-42", 15)
    report.check("typing runs a command", typed)
    time.sleep(1)
    vm.shot("02-terminal")

    def terminal():
        return next((x for x in vm.windows() if x["app_id"] == TERMINAL), {})

    for keys, want in ((("meta_l", "left"), "snapped-left"), (("meta_l", "up"), "snapped-top-left"),
                       (("meta_l", "right"), None)):
        vm.key(*keys)
        time.sleep(0.7)
        state = terminal().get("state", "")
        if want:
            report.check(f"Win+{keys[1]} gives {want}", state == want, state)
    vm.shot("03-snapped")

    vm.key("meta_l", "ctrl", "d")
    second = until(lambda: vm.outputs()[0]["active_workspace"] == 1, 10)
    report.check("Win+Ctrl+D makes a workspace", second)
    vm.key("meta_l", "ctrl", "left")
    report.check("Win+Ctrl+Left goes back", until(lambda: vm.outputs()[0]["active_workspace"] == 0, 10))

    # The pip: click minimizes the focused app, click again brings it back.
    vm.click(*bar_button(TERMINAL, w, h), w, h)
    report.check("clicking the open app minimizes it", until(lambda: terminal().get("minimized"), 10))
    vm.click(*bar_button(TERMINAL, w, h), w, h)
    report.check("clicking it again restores it", until(lambda: terminal().get("minimized") is False, 10))

    vm.click(*bar_button(FIREFOX, w, h), w, h)
    firefox = until(lambda: [x for x in vm.windows() if x["app_id"] == FIREFOX], 90, 1)
    report.check("Firefox opens from the task bar", firefox)
    time.sleep(10)
    vm.shot("04-firefox")
    memory("with a terminal and Firefox")
    window_buttons(vm, report, w, h)
    shell_surfaces(vm, report, w, h)

    # Files from the task bar, the calculator from search.
    def opens(app, name, shot):
        report.check(name, until(lambda: [x for x in vm.windows() if x["app_id"] == app], 20))
        time.sleep(2)
        vm.shot(shot)
        r = next((x["rect"] for x in vm.windows() if x["app_id"] == app), None)
        report.check(f"{app} is whole on the screen",
                     r and r["x"] >= 0 and r["y"] >= TOP and r["x"] + r["w"] <= w and r["y"] + r["h"] <= h - BAR, r)
        for x in vm.windows():
            if x["app_id"] == app:
                vm.nexus(f"close {x['id']}")
        report.check(f"{app} closes", until(lambda: not [x for x in vm.windows() if x["app_id"] == app], 10))

    if FILES in PINNED:
        vm.click(*bar_button(FILES, w, h), w, h)
        opens(FILES, "Files opens from the task bar", "23-files")
        vm.key("meta_l", "s")
        time.sleep(1.5)
        vm.type("calculator")
        time.sleep(1.5)
        vm.key("ret")
        opens(CALC, "the calculator opens from search", "24-calculator")

    # A second monitor comes and goes.
    connector = vm.sh("basename $(ls -d /sys/class/drm/card*-Virtual-2 | head -1)")[1].strip()
    vm.sh(f"echo on >/sys/class/drm/{connector}/status; udevadm trigger --action=change /sys/class/drm/{connector.split('-')[0]}")
    two = until(lambda: len(vm.outputs()) == 2, 20)
    report.check("second monitor plugged in", two, [o["name"] for o in vm.outputs()])
    if two:
        vm.key("meta_l", "shift", "right")
        where = lambda: [x["output"] for x in vm.windows() if x["focused"]]
        until(lambda: where() == ["Virtual-2"], 8)
        moved = where()
        report.check("Win+Shift+Right moves the window there", moved == ["Virtual-2"], moved)
        ppm = os.path.join(vm.run, "second.ppm")
        if not vm.gl:
            vm.qmp.cmd("screendump", filename=ppm, device="video0", head=1)
        try:
            write_png(os.path.join(vm.out, "05-second-monitor.png"), *read_ppm(ppm))
        except (OSError, ValueError, IndexError):
            report.fact("QEMU gave no picture of the second head")
    if two:
        screen_modes(vm, report)
    count = len(vm.windows())
    vm.sh(f"echo off >/sys/class/drm/{connector}/status; udevadm trigger --action=change /sys/class/drm/{connector.split('-')[0]}")
    one = until(lambda: len(vm.outputs()) == 1, 20)
    report.check("second monitor unplugged, windows kept", one and len(vm.windows()) == count
                 and all(x["output"] == "Virtual-1" for x in vm.windows()), [x["output"] for x in vm.windows()])
    vm.sh(f"echo detect >/sys/class/drm/{connector}/status")

    # Another console and back.
    vm.key("ctrl", "alt", "f3")
    away = until(lambda: vm.sh("cat /sys/class/tty/tty0/active")[1].strip() == "tty3", 10)
    report.check("Ctrl+Alt+F3 leaves the desktop", away)
    time.sleep(1.5)
    vm.shot("06-console")
    vm.key("ctrl", "alt", "f1")
    back = until(lambda: vm.sh("cat /sys/class/tty/tty0/active")[1].strip() == "tty1", 10)
    time.sleep(2)
    vm.shot("07-back")
    report.check("Ctrl+Alt+F1 returns to it", back)

    def redrawn():
        picture = vm.screen()
        return (classify(picture) != "black"
                and close(pixel(picture, 3, h - 30), pixel(picture, w - 3, h - 30), 40)), classify(picture)

    report.seen("the desktop is redrawn after switching back", redrawn)
    if terminal():
        vm.click(*bar_button(TERMINAL, w, h), w, h)
        time.sleep(1)
        if terminal().get("minimized"):
            vm.click(*bar_button(TERMINAL, w, h), w, h)
            time.sleep(1)
        vm.type("echo back > /tmp/back\n")
        report.check("input works after switching back", until(
            lambda: vm.sh("cat /tmp/back 2>/dev/null")[1].strip() == "back", 10))

    # The shell dies: windows stay, it returns.
    before, shell = [x["id"] for x in vm.windows()], vm.pid("nexus-shell")
    vm.sh(f"kill -9 {shell}")
    again = until(lambda: vm.pid("nexus-shell") not in ("", shell), 20)
    time.sleep(3)
    vm.shot("08-shell-back")
    report.check("a killed shell returns", again)
    report.check("the windows stayed", [x["id"] for x in vm.windows()] == before, before)

    # Nothing to do: nothing drawn.
    for x in vm.windows():
        vm.nexus(f"close {x['id']}")
    until(lambda: not vm.windows(), 20)
    vm.key("esc")
    time.sleep(3)
    ticks = lambda: int(vm.sh("awk '{print $14+$15}' /proc/$(pgrep -x nexus-comp)/stat")[1].strip() or 0)
    second = lambda: int(vm.sh("date +%S")[1].strip())
    frames = lambda: vm.stats().get("frames", 0)
    # Just after a minute has changed, so that the clock has nothing to show.
    time.sleep((62 - second()) % 60)
    start, cpu = frames(), ticks()
    time.sleep(10)
    drawn, cpu = frames() - start, ticks() - cpu
    report.check("idle desktop draws no frames", drawn == 0, f"{drawn} frames, {cpu} CPU ticks in 10 s")
    # And across one change of the minute: the clock, drawn once.
    time.sleep((55 - second()) % 60)
    start = frames()
    time.sleep(10)
    drawn = frames() - start
    report.check("a new minute draws one frame", drawn == 1, f"{drawn} frames")

    # Screens off and on.
    vm.nexus("""'{"cmd":"screens","on":false}'""")
    time.sleep(2)
    vm.shot("09-screens-off")
    off = None if vm.gl else classify(vm.screen())
    vm.key("shift")
    time.sleep(2)
    report.seen("screens turn off over IPC and on with a key",
                lambda: (off != "desktop" and classify(vm.screen()) == "desktop", f"off: {off}"))

    # The window manager dies: it is started once more.
    old = vm.pid("nexus-comp")
    vm.sh(f"kill -9 {old}")
    back = until(lambda: vm.pid("nexus-comp") not in ("", old) and vm.pid("nexus-shell"), 30)
    recovered = vm.gl or until(lambda: classify(vm.screen()) == "desktop", 30)
    time.sleep(5)
    vm.shot("10-recovered")
    report.check("a killed window manager returns with its shell", back and recovered)
    vm.click(*bar_button(TERMINAL, w, h), w, h)
    report.check("and works", until(lambda: [x for x in vm.windows() if x["app_id"] == TERMINAL], 20))


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
