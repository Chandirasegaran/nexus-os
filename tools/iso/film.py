"""Films the installed system in QEMU: clips for the website and the tour.

    NEXUS_VM_RES=1600x900 NEXUS_ISO=... NEXUS_VM_DIR=... python3 -B tools/iso/film.py OUT [SCENE...]

Needs the installed disk of `install_test.py uefi` and the image nexusos-media
(ffmpeg). Every scene becomes OUT/SCENE.mkv; stills are OUT/*.png."""
import base64, json, os, subprocess, sys, threading, time

from vmlib import VM, login_screen, read_ppm
from install_test import BASE, PASSWORD, USER, Scenario, qcow2
from login_test import as_user, installed_vm, launch, nexus, session, until

RATE = 60
W, H = (int(n) for n in os.environ.setdefault("NEXUS_VM_RES", "1600x900").split("x"))


class Camera:
    """The screen, RATE pictures a second, into one file at a time."""

    def __init__(self, vm, out):
        self.vm, self.out, self.stop = vm, out, threading.Event()
        lock, plain = threading.Lock(), vm.qmp.cmd

        def cmd(*a, **k):
            with lock:
                return plain(*a, **k)
        vm.qmp.cmd = cmd

    def __call__(self, name):
        self.name = name
        return self

    def __enter__(self):
        self.stop.clear()
        self.proc = subprocess.Popen(
            ["docker", "run", "--rm", "-i", "--network", "none", "--cpus", "3", "-v", f"{self.out}:/o", "nexusos-media",
             "ffmpeg", "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", str(RATE),
             "-i", "-", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "12", "-pix_fmt", "yuv444p", f"/o/{self.name}.mkv"],
            stdin=subprocess.PIPE)
        self.thread = threading.Thread(target=self.roll)
        self.thread.start()
        time.sleep(1.2)

    def roll(self):
        path = os.path.join(self.vm.run, "film.ppm")
        start, frame, last, taken = time.monotonic(), 0, bytes(W * H * 3), 0
        while not self.stop.is_set():
            try:
                self.vm.qmp.cmd("screendump", filename=path)
                w, h, rgb = read_ppm(path)
                if (w, h) == (W, H):
                    last = bytes(rgb)
                    taken += 1
            except (OSError, ValueError, IndexError):
                pass
            due = int((time.monotonic() - start) * RATE) + 1
            for _ in range(due - frame):
                self.proc.stdin.write(last)
            if due <= frame:
                time.sleep(0.004)
            frame = max(due, frame)
        print(f"{self.name}: {frame / RATE:.1f} s, {taken / max(1, frame) * RATE:.0f} real pictures a second", flush=True)

    def __exit__(self, *exc):
        time.sleep(0.6)
        self.stop.set()
        self.thread.join()
        self.proc.stdin.close()
        self.proc.wait(60)


class Hand:
    """A pointer that moves like a hand."""

    def __init__(self, vm):
        self.vm, self.at = vm, (W // 2, H // 2)

    def event(self, *events):
        self.vm.qmp.cmd("input-send-event", events=list(events))

    def to(self, x, y, took=0.55):
        x0, y0 = self.at
        start = time.monotonic()
        while True:
            t = min(1.0, (time.monotonic() - start) / took)
            e = t * t * (3 - 2 * t)
            px, py = x0 + (x - x0) * e, y0 + (y - y0) * e
            self.event({"type": "abs", "data": {"axis": "x", "value": int(px * 32767 / W)}},
                       {"type": "abs", "data": {"axis": "y", "value": int(py * 32767 / H)}})
            if t >= 1:
                break
            time.sleep(0.012)
        self.at = (x, y)

    def press(self, down):
        self.event({"type": "btn", "data": {"down": down, "button": "left"}})

    def click(self, x=None, y=None):
        if x is not None:
            self.to(x, y)
        time.sleep(0.15)
        self.press(True)
        time.sleep(0.08)
        self.press(False)


# The colour to film in: NEXUS_LOOK. Pollen has the wallpaper of the system; the
# others need NEXUS_WALLS, a folder with one picture per colour.
LOOKS = {"pollen": ("#F4C430", "#153A30", "#DCE9E2"), "sky": ("#7CC4E8", "#14304A", ""),
         "coral": ("#FF9478", "#3F1F1B", ""), "lilac": ("#C9A9F2", "#2A2145", "")}


def main(out, wanted):
    look = os.environ.get("NEXUS_LOOK", "pollen")
    accent0 = LOOKS[look][0]
    os.makedirs(out, exist_ok=True)
    s = Scenario(f"film-{os.environ.get('NEXUS_LOOK', 'pollen')}")
    os.environ["NEXUS_VM_CPU"] = "host,model-id=Virtual processor"
    base = os.path.join(BASE, "uefi")
    disk = qcow2(s.path("disk.qcow2"), backing=os.path.join(base, "disk.qcow2"))
    machine = dict(vars_file=os.path.join(base, "vars.fd"), tablet=True)

    def windows():
        try:
            return json.loads(nexus(vm, "windows"))["windows"]
        except (ValueError, KeyError):
            return []

    def clear():
        for w in windows():
            as_user(vm, f"NEXUS_SOCKET=$(ls $XDG_RUNTIME_DIR/nexus-wayland-*.sock | head -1) nexus-msg close {w['id']}")
        until(lambda: not windows(), 6)
        time.sleep(0.8)

    def app(command, seconds=2.0):
        before = {w["id"] for w in windows()}
        launch(vm, command)
        until(lambda: {w["id"] for w in windows()} - before, 20)
        time.sleep(seconds)

    def settings(dark=True, accent=accent0, vm=None):
        vm = vm or film
        text = (f'[appearance]\\ndark = {str(dark).lower()}\\naccent = "{accent}"\\n\\n[weather.city]\\nname = "Lisbon"\\n'
                'latitude = 38.7223\\nlongitude = -9.1393\\n')
        if look != "pollen":
            text += '\\n[wallpaper]\\npicture = "/home/%s/.wall.png"\\n' % USER
        as_user(vm, f"mkdir -p ~/.config/nexus; printf '{text}' > ~/.config/nexus/settings.toml.new; "
                    "mv ~/.config/nexus/settings.toml.new ~/.config/nexus/settings.toml")

    # A name for the person and the computer, before the first picture.
    with VM(s.dir, "before", "uefi", [disk], **machine) as first:
        first.ready()
        with open(os.path.join(os.path.dirname(__file__), "../../distro/overlay/usr/libexec/nexus/start-session"), "rb") as f:
            first.sh(f"echo {base64.b64encode(f.read()).decode()} | base64 -d > /usr/libexec/nexus/start-session", check=True)
        first.sh(f"usermod -c 'Sam' {USER}; echo nexus > /etc/hostname; sed -i 's/nexustest/nexus/g' /etc/hosts; rm -f /home/{USER}/.zsh_history")
        if look != "pollen":
            with open(os.path.join(os.environ["NEXUS_WALLS"], f"{look}.png"), "rb") as f:
                data = base64.b64encode(f.read()).decode()
            for at in range(0, len(data), 60000):
                first.sh(f"echo {data[at:at + 60000]} >> /tmp/wall", check=True)
            first.sh(f"base64 -d /tmp/wall > /home/{USER}/.wall.png; chown {USER}: /home/{USER}/.wall.png", check=True)
        # Sign in once, so the login screen and the start screen know the colours.
        settings(vm=first)
        first.wait_screen(login_screen, 60)
        time.sleep(1.5)
        first.type(PASSWORD + "\n")
        until(lambda: session(first), 30)
        time.sleep(6)
        first.sh(f"grep -qi '{accent0}' /var/lib/nexus/splash.conf 2>/dev/null || "
                 f"busctl call org.nexusos.Splash1 /org/nexusos/Splash1 org.nexusos.Splash1 SetColours ss '{accent0}' follow")
        print(first.sh("cat /var/lib/nexus/splash.conf; ls /var/lib/nexus/greeter")[1], flush=True)
        first.sh("sync; systemctl poweroff --no-block")
        first.proc.wait(60)

    vm = VM(s.dir, "film", "uefi", [disk], **machine)
    film = vm
    camera, hand = Camera(vm, out), Hand(vm)

    def still(name):
        os.replace(vm.shot(f"film-{name}"), os.path.join(out, f"{name}.png"))

    def boot():
        with camera("boot"):
            vm.ready()
            vm.wait_screen(login_screen, 60)
            time.sleep(1.5)
            vm.type(PASSWORD)
            time.sleep(0.4)
            vm.key("ret")
            until(lambda: session(vm), 30)
            time.sleep(6)

    def files():
        as_user(vm, r"""cd; mkdir -p Documents/Budget Documents/Letters Pictures/Trip
printf 'Plan for the week\n\n- Send the offer to the print shop\n- Call the bank about the card\n- Book the train\n' > Documents/Week.txt
printf '%s\n' item,cost paper,12.50 ink,31.20 stamps,9.00 > Documents/Budget/january.csv
ev() { mkdir -p .local/share/nexus/calendars/Personal; printf 'BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//film//EN\r\nBEGIN:VEVENT\r\nUID:film-%s\r\nDTSTAMP:20261201T000000Z\r\nDTSTART:%s\r\nDTEND:%sT%s\r\nSUMMARY:%s\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n' $1 $2 ${3%??????} ${3#????????} "$4" > .local/share/nexus/calendars/Personal/film-$1.ics; }
ev 0 20261203T093000 20261203103000 'Dentist'; ev 1 20261207T100000 20261207110000 'Team meeting'; ev 2 20261214T100000 20261214110000 'Team meeting'; ev 3 20261216T123000 20261216133000 'Lunch with Mira'; ev 4 20261210T150000 20261210160000 'Print shop'; ev 5 20261223T084000 20261223104000 'Train'; ev 6 20261221T100000 20261221110000 'Team meeting'; ev 7 20261229T110000 20261229120000 'Call the bank'; ev 8 20261218T193000 20261218213000 'Concert'
printf 'Dear all,\n\nthe meeting moves to Thursday, 10:00.\n' > Documents/Letters/meeting.txt""")

    def start():
        with camera("start"):
            hand.to(W // 2, H // 2 + 60, 0.3)
            vm.key("meta_l")
            time.sleep(1.4)
            for c in "calc":
                vm.key(c)
                time.sleep(0.12)
            time.sleep(0.9)
            vm.key("ret")
            time.sleep(1.8)
            for c in "128*1.18":
                vm.type(c)
                time.sleep(0.14)
            time.sleep(0.4)
            vm.key("ret")
            time.sleep(1.5)
        still("calculator")
        clear()

    def snap():
        with camera("snap"):
            app("nexus-files", 0.9)
            vm.key("meta_l", "left")
            time.sleep(1.1)
            app("nexus-edit ~/Documents/Week.txt", 0.9)
            vm.key("meta_l", "right")
            time.sleep(1.4)
            vm.key("meta_l", "tab")
            time.sleep(1.8)
            vm.key("esc")
            time.sleep(1.0)
        still("two-windows")
        clear()

    def quick():
        with camera("quick"):
            vm.key("meta_l", "a")
            time.sleep(1.6)
            vm.key("esc")
            time.sleep(0.7)
            vm.key("meta_l", "n")
            time.sleep(1.6)
            vm.key("esc")
            time.sleep(0.6)
        vm.key("meta_l", "a")
        time.sleep(1.5)
        still("quick-settings")
        vm.key("esc")

    def colours():
        app("nexus-settings", 2)
        with camera("colours"):
            for accent in ("#4C9BE8", "#E8705A", "#8E7CC3", "#F4C430"):
                settings(True, accent)
                time.sleep(1.3)
            settings(False)
            time.sleep(1.8)
            settings(True)
            time.sleep(1.2)
        still("settings")
        settings(False)
        time.sleep(1.5)
        still("settings-light")
        settings(True)
        clear()

    def panels():
        app("nexus-edit", 1)
        for text in ("https://www.debian.org", "Meeting on Thursday, 10:00", "Train leaves at 8:40"):
            vm.type(text)
            vm.key("ctrl", "a")
            vm.key("ctrl", "c")
            time.sleep(0.4)
            vm.key("delete")
        vm.type("See you on Thursday ")
        with camera("panels"):
            vm.key("meta_l", "v")
            time.sleep(1.7)
            vm.key("esc")
            time.sleep(0.5)
            vm.key("meta_l", "dot")
            time.sleep(1.2)
            for c in "party":
                vm.key(c)
                time.sleep(0.12)
            time.sleep(0.9)
            vm.key("ret")
            time.sleep(1.2)
            vm.key("esc")
            time.sleep(0.5)
            vm.key("meta_l", "shift", "s")
            time.sleep(1.8)
            vm.key("esc")
            time.sleep(0.6)
        vm.sh(f"pkill -u {USER} -x nexus-edit")
        clear()

    def terminal():
        app("nexus-terminal", 1.5)
        with camera("terminal"):
            for line in ("fastfetch\n", "ls ~/Documents\n"):
                for c in line:
                    vm.type(c)
                    time.sleep(0.05)
                time.sleep(1.6)
        still("terminal")
        clear()

    def apps():
        for name, command, seconds in (("weather", "nexus-weather", 7), ("calendar", "nexus-calendar", 3), ("files", "nexus-files", 2.5),
                                       ("tasks", "nexus-tasks", 5), ("clock", "nexus-clock", 2.5), ("store", "nexus-apps", 5)):
            app(command, seconds)
            still(name)
            clear()

    def lock():
        with camera("lock"):
            vm.key("meta_l", "l")
            time.sleep(2.4)
            vm.key("spc")
            time.sleep(1.0)
            vm.type(PASSWORD)
            time.sleep(0.3)
            vm.key("ret")
            time.sleep(2.0)

    scenes = {"start": start, "snap": snap, "quick": quick, "colours": colours, "panels": panels, "terminal": terminal,
              "apps": apps, "lock": lock}
    with vm:
        boot()
        settings()
        files()
        time.sleep(3)
        still("desktop")
        for name in wanted or scenes:
            try:
                scenes[name]()
            except Exception as err:  # One bad scene must not cost the others.
                print(f"{name}: {type(err).__name__}: {err}", flush=True)
                clear()
        vm.sh("systemctl poweroff")


if __name__ == "__main__":
    main(os.path.abspath(sys.argv[1]), sys.argv[2:])
