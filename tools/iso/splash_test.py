"""Tests of nexus-splash in QEMU. Started by test-splash.sh.

The live ISO's kernel and initramfs are booted directly, so that each run can
have its own kernel command line and colour file. UEFI, BIOS and Secure Boot
through GRUB are covered by test-boot.sh and test-install.sh.
"""
import base64
import statistics
import os, re, select, shutil, socket, subprocess, sys, tempfile, time

from qemu_boot import Qmp, close, write_png
from vmlib import AGENT, KEYS, VM, WANT, credential

BASE = "boot=live quiet splash loglevel=3 vt.global_cursor_default=0"
# The kernel's log, systemd's and ours on the serial port.
DEBUG = ("console=ttyS0,115200 console=tty0 ignore_loglevel printk.devkmsg=on log_buf_len=4M "
         "systemd.log_target=kmsg nexus.splash.debug")
GREEN, POLLEN = (0x15, 0x3A, 0x30), (0xF4, 0xC4, 0x30)
# One row: (accent, --background, the background that must appear).
COLOURS = {
    "default": ("#F4C430", "follow", GREEN),
    "sky": ("#7CC4E8", "follow", (0x14, 0x30, 0x4A)),
    "black": ("#FF9478", "black", (0, 0, 0)),
    "light": ("#8A2BE2", "#F4F1E8", (0xF4, 0xF1, 0xE8)),
}
HANG = """cat >/etc/systemd/system/nx-hang.service <<'UNIT'
[Unit]
Description=Nexus hang test
[Service]
ExecStart=/bin/sleep infinity
ExecStop=/bin/sleep 12
TimeoutStopSec=90
UNIT
systemctl daemon-reload
systemctl start nx-hang"""


# For quick tries: a newer program than the ISO's, put into both the initramfs
# and the running system. The real check runs without it.
SWAP = os.environ.get("NEXUS_SPLASH_BIN")


def cpio(name, data):
    """A newc archive with one executable file (its directories exist already)."""
    def entry(name, mode, data):
        head = [1, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(name) + 1, 0]
        out = b"070701" + "".join(f"{v:08X}" for v in head).encode() + name.encode() + b"\0"
        out += b"\0" * (-len(out) % 4)
        return out + data + b"\0" * (-len(data) % 4)

    out = entry(name, 0o100755, data) + entry("TRAILER!!!", 0, b"")
    return out + b"\0" * (-len(out) % 512)


class Guest(VM):
    """vmlib's VM, started from a kernel and an initramfs."""

    def __init__(self, out, name, files, cmdline, iso):
        os.makedirs(out, exist_ok=True)
        self.out, self.name = out, name
        self.serial = os.path.join(out, f"{name}.serial.log")
        self.run = tempfile.mkdtemp(prefix="nx")
        sock = {k: os.path.join(self.run, k) for k in ("qmp", "agent")}
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "4", "-m", "2048",
               "-machine", "q35", "-display", "none", "-vga", "none", "-device", "virtio-vga",
               "-serial", f"file:{self.serial}", "-qmp", f"unix:{sock['qmp']},server=on,wait=off",
               "-rtc", "base=localtime", "-no-reboot",
               "-kernel", files[0], "-initrd", files[1], "-append", cmdline,
               "-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0",
               "-device", "virtio-serial-pci",
               "-chardev", f"socket,id=agent,path={sock['agent']},server=on,wait=off",
               "-device", "virtserialport,chardev=agent,name=nx",
               "-drive", f"if=none,id=cd,media=cdrom,readonly=on,file={iso}",
               "-device", "ide-cd,drive=cd",
               "-smbios", credential("systemd.extra-unit.nx-agent.service", AGENT),
               "-smbios", credential("systemd.unit-dropin.multi-user.target", WANT)]
        if SWAP:
            raw = os.path.join(out, "swap.raw")
            shutil.copyfile(SWAP, raw)
            with open(raw, "r+b") as f:
                f.truncate((os.path.getsize(SWAP) + 511) // 512 * 512)
            cmd += ["-drive", f"if=none,id=swap,format=raw,file={raw}",
                    "-device", "virtio-blk-pci,drive=swap,serial=nxswap"]
        self.proc = subprocess.Popen(cmd)
        self.qmp = Qmp(sock["qmp"])
        self.agent = socket.socket(socket.AF_UNIX)
        self.agent.connect(sock["agent"])
        self.buffer = b""
        self.started = time.monotonic()


class Watch:
    """Looks at the screen over and over and names what it sees."""

    def __init__(self, vm, label, bg, accent):
        self.vm, self.label, self.bg, self.accent = vm, label, bg, accent
        self.seen = []  # (seconds, kind)
        self.saved = 0
        self.last_saved = -10.0

    def kind(self, w, h, rgb):
        def at(x, y):
            return rgb[(y * w + x) * 3:(y * w + x) * 3 + 3]

        def flat(x0, y0, x1, y1, step):
            return all(close(at(x, y), self.bg, 3) for y in range(y0, y1, step) for x in range(x0, x1, step))

        corners = [at(1, 1), at(w - 2, 1), at(1, h - 2), at(w - 2, h - 2)]
        if all(close(c, self.bg, 3) for c in corners) and flat(0, 0, min(w, 400), 180, 3):
            # The dot sits up and to the right of the centre.
            s = 2 if h >= 1800 else 1
            return "splash" if close(at(w // 2 + 50 * s, h // 2 - 50 * s), self.accent, 12) else "plain"
        if max(max(at(x, y)) for y in range(0, h, 11) for x in range(0, w, 11)) < 16:
            return "black"
        return "other"

    def look(self, every=None):
        try:
            picture = self.vm.screen()
            kind = self.kind(*picture)
        except (OSError, ValueError, IndexError, ConnectionError):
            return None
        now = time.monotonic() - self.vm.started
        changed = not self.seen or self.seen[-1][1] != kind
        self.seen.append((now, kind))
        if changed or (every and now - self.last_saved >= every):
            write_png(os.path.join(self.vm.out, f"{self.label}-{self.saved:02d}-{kind}.png"), *picture)
            self.saved += 1
            self.last_saved = now
        return kind

    def runs(self):
        out = []
        for _, kind in self.seen:
            if out and out[-1][0] == kind:
                out[-1][1] += 1
            else:
                out.append([kind, 1])
        return " ".join(f"{k}x{n}" for k, n in out)

    def blacks(self, from_start=False):
        """(when, how long) of each black after the splash first appeared (at a
        shutdown: after the desktop was last asked to end, `from_start`)."""
        first = next((i for i, (_, k) in enumerate(self.seen) if k == "splash"), None)
        if first is None or self.bg == (0, 0, 0):
            return []
        out, began = [], None
        for t, kind in self.seen[0 if from_start else first:]:
            if kind == "black":
                began = t if began is None else began
            elif began is not None:
                out.append((round(began, 2), round(t - began, 2)))
                began = None
        if began is not None:
            out.append((round(began, 2), round(self.seen[-1][0] - began, 2)))
        return out

    def bad(self, from_start=False, longer=0.0):
        """Blacks of more than `longer` seconds."""
        if not any(k == "splash" for _, k in self.seen):
            return ["no splash frame"]
        return [f"{t:.2f}s black for {d:.2f}s" for t, d in self.blacks(from_start) if d >= longer]


# At the start the real graphics driver takes over from the firmware's picture;
# the screen is off for a few hundredths of a second while it does (QEMU's
# virtio card resets). Printed, and failed when it lasts half a second.
TAKEOVER = 0.5


class Test:
    def __init__(self, name, out, iso, files):
        self.name, self.iso, self.files = name, iso, files
        self.dir = os.path.join(out, name)
        shutil.rmtree(self.dir, ignore_errors=True)
        os.makedirs(self.dir)
        self.failed = []

    def check(self, what, ok, detail=""):
        print(f"  [{'ok' if ok else 'FAIL'}] {what}" + (f"  ({detail})" if detail else ""), flush=True)
        if not ok:
            self.failed.append(what)

    def note(self, text):
        print(f"  {text}", flush=True)

    def initrd(self, colours):
        """The initramfs behind the colour file, as GRUB would load them."""
        accent, background, _ = COLOURS[colours]
        early = self.files[2]
        if colours != "default":
            early = os.path.join(self.dir, "splash.img")
            run_in_container(self.files[3], ["set-colours", "--accent", accent, "--background", background,
                                             "--out", "/out/splash.img"], self.dir)
        both = os.path.join(self.dir, "initrd")
        with open(both, "wb") as f:
            for part in (early, self.files[1]):
                with open(part, "rb") as p:
                    data = p.read()
                f.write(data + b"\0" * (-len(data) % 4))
            if SWAP:
                with open(SWAP, "rb") as p:
                    f.write(cpio("usr/bin/nexus-splash", p.read()))
        return both

    def boot(self, label="boot", colours="default", extra="", video="", base=BASE, debug=DEBUG):
        cmdline = " ".join(x for x in (base, debug, video, extra) if x)
        vm = Guest(self.dir, label, (self.files[0], self.initrd(colours)), cmdline, self.iso)
        accent, _, bg = COLOURS[colours]
        watch = Watch(vm, label, bg, tuple(bytes.fromhex(accent[1:])))
        deadline = time.monotonic() + 120
        ready = False
        while time.monotonic() < deadline and vm.proc.poll() is None:
            watch.look()
            while select.select([vm.agent], [], [], 0)[0]:
                vm.buffer += vm.agent.recv(65536)
            if b"NX_READY" in vm.buffer:
                vm.buffer = vm.buffer.split(b"NX_READY", 1)[1].lstrip(b"\r\n")
                ready = True
                break
        if not ready:
            vm.shot("no-agent")
            vm.kill()
            raise RuntimeError("the live system did not start")
        # The desktop arrives and the splash leaves.
        end = time.monotonic() + 40
        while time.monotonic() < end:
            watch.look()
            code, _ = vm.sh("test -e /run/nexus-splash-released && ! pgrep -f 'nexus-splash boot' >/dev/null")
            if code == 0 and watch.seen[-1][1] == "other":
                break
        for _ in range(10):
            watch.look()
        if SWAP:
            vm.sh(f"head -c {os.path.getsize(SWAP)} /dev/disk/by-id/virtio-nxswap >/usr/bin/nexus-splash.new && "
                  "chmod 755 /usr/bin/nexus-splash.new && mv /usr/bin/nexus-splash.new /usr/bin/nexus-splash", check=True)
            for unit in ("nexus-splash-end.service", "nexus-splash-shutdown.service", "session-.scope.d/nexus-splash.conf"):
                with open(os.path.join(os.path.dirname(__file__), "../../distro/overlay/etc/systemd/system", unit), "rb") as f:
                    text = base64.b64encode(f.read()).decode()
                path = f"/etc/systemd/system/{unit}"
                vm.sh(f"mkdir -p {os.path.dirname(path)} && echo {text} | base64 -d >{path}", check=True)
            vm.sh("systemctl daemon-reload && systemctl start nexus-splash-end", check=True)
        return vm, watch

    def shutdown(self, vm, watch, escape=False, command="systemctl poweroff --no-block"):
        watch.label = watch.label.replace("boot", "down")
        watch.seen, watch.saved, watch.last_saved = [], 0, -10.0
        began = time.monotonic()
        vm.sh(command)
        pressed = released = False
        while vm.proc.poll() is None and time.monotonic() - began < 90:
            watch.look(every=0.7)
            if escape and not pressed and time.monotonic() - began > 7:
                vm.key("esc")
                time.sleep(0.3)
                vm.shot("details")
                pressed = True
            if pressed and not released and time.monotonic() - began > 9:
                vm.key("esc")
                released = True
        took = time.monotonic() - began
        off = vm.proc.poll() is not None
        vm.kill()
        return off, took


def run_in_container(binary, args, out):
    subprocess.run(["docker", "run", "--rm", "-v", f"{binary}:/nexus-splash:ro", "-v", f"{out}:/out", "debian:trixie",
                    "/nexus-splash", *args], check=True)


def ours(log):
    return [l.split("nexus-splash: ", 1)[1] for l in log.splitlines() if "nexus-splash: " in l]


def frame_report(test, lines, label):
    """lines: 'output refreshes microseconds period'."""
    rows = [(int(f[1]), int(f[2]), int(f[3])) for f in (l.split() for l in lines) if len(f) == 4]
    if not rows:
        test.check(f"{label}: frames were logged", False)
        return
    period = rows[0][2]
    one = sum(1 for seq, us, p in rows if seq == 1)
    near = sum(1 for _, us, p in rows if abs(us - p) <= p * 0.25)
    gaps = sorted(r[1] for r in rows)
    test.note(f"{label}: {len(rows)} intervals, refresh {period} us, median {gaps[len(gaps) // 2]} us, "
              f"1%={gaps[len(gaps) // 100]} 99%={gaps[len(gaps) * 99 // 100]} max={gaps[-1]} us; "
              f"one refresh by the kernel's count {100 * one / len(rows):.2f}%, "
              f"within a quarter refresh by time {100 * near / len(rows):.2f}%")
    test.check(f"{label}: 99 of 100 frames one refresh apart", len(rows) >= 100 and near >= 0.99 * len(rows),
               f"{near} of {len(rows)}")


def compare_lines(test, log):
    """Every line shown for a unit has that unit stopping in systemd's log."""
    shown = [l[6:].split("\t") for l in ours(log) if l.startswith("shown ") and not l.startswith("shown final")]
    stopping = [l for l in log.splitlines() if re.search(r"systemd\[1\]: .*(Stopping|Unmounting|Deactivating|Stopped|Unmounted)", l)]
    missing = [u for u, _ in shown if not any(u in l for l in stopping)]
    for unit, line in shown:
        test.note(f"shown: {line:50} {unit}")
    for line in (l for l in ours(log) if l.startswith("shown final")):
        test.note(line.replace("\t", " "))
    test.check("every shown line matches systemd's log", shown and not missing,
               f"{len(shown)} lines" + (f", unmatched {missing}" if missing else ""))


def scenario_main(test, colours="default", video="", label="main"):
    vm, watch = test.boot(colours=colours, video=video)
    test.check("splash seen, then the desktop", any(k == "splash" for _, k in watch.seen)
               and watch.seen[-1][1] == "other", watch.runs())
    test.note(f"blacks while the driver takes over (start, seconds): {watch.blacks()}")
    test.check("never black for half a second from splash to desktop", not watch.bad(longer=TAKEOVER), str(watch.bad()[:5]))
    _, frames = vm.sh("cat /run/nexus-splash/frames.log")
    frame_report(test, frames.splitlines(), "boot")
    _, out = vm.sh("dmesg | grep -o 'nexus-splash: .*'; systemd-analyze time; "
                   "systemctl --failed --no-legend --plain; echo failed=$(systemctl --failed --no-legend | wc -l); "
                   "cat /var/lib/nexus/splash-times; pgrep -af nexus-splash; dpkg -l plymouth | tail -1")
    for line in out.splitlines():
        test.note("| " + line)
    test.check("no failed units", "failed=0" in out)
    vm.sh(HANG, check=True)
    off, took = test.shutdown(vm, watch, escape=True)
    log = vm.log()
    test.check("powered off", off, f"{took:.1f} s with a unit that takes 12 s")
    test.check("no black frame during shutdown", not watch.bad(True), watch.runs())
    test.check("the slow step shows its time and limit",
               any(re.search(r"Waiting for Nexus hang test, \d+ of 90 seconds", l) for l in ours(log)))
    test.check("Escape showed the details", "details shown" in ours(log) and "details hidden" in ours(log))
    compare_lines(test, log)
    test.check("the last messages were followed", any(l.startswith("shown final\t") for l in ours(log)))
    for line in ours(log):
        if line.startswith(("frames ", "took ", "screen ")):
            test.note("| " + line)


def scenario_colours(test):
    for colours in ("sky", "black", "light"):
        vm, watch = test.boot(f"boot-{colours}", colours=colours)
        test.check(f"{colours}: splash in its colours", sum(k == "splash" for _, k in watch.seen) > 3, watch.runs())
        # The shutdown screen takes the installed file.
        accent, background, _ = COLOURS[colours]
        vm.sh(f"nexus-splash set-colours --accent '{accent}' --background '{background}'", check=True)
        vm.sh(HANG.replace("sleep 12", "sleep 3"), check=True)
        off, _ = test.shutdown(vm, watch)
        test.check(f"{colours}: shutdown in its colours", off and sum(k == "splash" for _, k in watch.seen) > 2,
                   watch.runs())


def scenario_repeat(test, count=10):
    black_boot, black_down, off_times, ready, short = [], [], [], [], []
    for n in range(count):
        vm, watch = test.boot(f"boot{n}")
        black_boot += watch.bad(longer=TAKEOVER)
        short += watch.blacks()
        _, out = vm.sh("dmesg | grep -o 'nexus-splash: .*'")
        ready += [l for l in out.splitlines() if "released" in l]
        off, took = test.shutdown(vm, watch)
        black_down += watch.bad(True)
        off_times.append(took if off else None)
        test.note(f"run {n + 1}: released [{ready[-1] if ready else '-'}], off in {took:.1f} s; down: {watch.runs()}")
    test.note(f"blacks at start (start, seconds): {short}")
    test.check(f"{count} starts never black for half a second", not black_boot, str(black_boot[:5]))
    test.check(f"{count} shutdowns without a black frame", not black_down, str(black_down[:5]))
    test.check(f"{count} shutdowns ended", all(off_times))


def scenario_times(test):
    """Start and shutdown with and without the splash, turn about, so that a
    busy host slows both alike. Without the debug options: writing the kernel's
    log to the serial port takes its own time."""
    result = {"with": [], "without": []}
    for n in range(8):
        for label, base in (("with", BASE), ("without", BASE.replace(" splash", ""))):
            vm, watch = test.boot(f"boot-{label}{n}", base=base, debug="")
            _, out = vm.sh("systemd-analyze time | head -1; "
                           "systemctl show -p ActiveEnterTimestampMonotonic --value greetd")
            first, greetd = out.strip().splitlines()[0], int(out.strip().splitlines()[-1]) / 1e6
            m = re.search(r"([\d.]+)s \(kernel\) \+ ([\d.]+)s \(userspace\)", first)
            kernel = float(m.group(1))
            off, took = test.shutdown(vm, watch)
            # Seconds from power on to the login screen's service.
            result[label].append((kernel + greetd, took))
            test.note(f"{n} {label} splash: greeter after {kernel + greetd:.2f} s, off in {took:.2f} s ({first})")
    (boot_with, down_with), (boot_without, down_without) = (
        [statistics.median(column) for column in zip(*result[label])] for label in ("with", "without"))
    test.note(f"median greeter: with {boot_with:.2f} s, without {boot_without:.2f} s")
    test.note(f"median shutdown: with {down_with:.2f} s, without {down_without:.2f} s")
    # Each pair ran under the same load, so the pairs are compared, not the two
    # medians: a busy host in some runs would otherwise decide the result.
    boot, down = (statistics.median(w[i] - o[i] for w, o in zip(result["with"], result["without"]))
                  for i in (0, 1))
    test.check("start-up grows by less than 0.1 s", boot < 0.1, f"{boot:+.2f} s, median of the pairs")
    test.check("shutdown is not delayed", down <= 0.5, f"{down:+.2f} s")


def scenario_password(test):
    """The password screen and its protocol, on a running system. The real
    initramfs prompt is covered by test-install.sh encrypted."""
    vm, watch = test.boot()
    # The desktop owns the screen; end it so the splash can have it.
    vm.sh("systemctl stop greetd; sleep 1; nexus-splash boot", check=True)
    time.sleep(1)

    def ask(label, typed, slow=0.0):
        vm.sh("rm -f /run/answer /run/code; (nexus-splash ask-password 'Please unlock disk test: ' "
              ">/run/answer; echo $? >/run/code) >/dev/null 2>&1 &")
        time.sleep(1.0)
        vm.shot(f"{label}-asked")
        for c in typed:
            vm.type(c)
            time.sleep(slow)
        vm.shot(f"{label}-typed")
        vm.key("ret")
        time.sleep(0.5)
        _, out = vm.sh("cat /run/code; echo; cat /run/answer; echo")
        return out.rstrip("\n").splitlines()

    first = ask("first", "wrong one")
    test.check("the typed password reaches the asker", first[:1] == ["0"] and first[-1] == "wrong one", str(first))
    vm.key("caps_lock")
    second = ask("again", "")
    vm.key("caps_lock")
    test.check("an empty answer is possible", second[:1] == ["0"], str(second))
    third = ask("slow", "Right-Pass9", slow=0.6)
    test.check("slow typing with capitals and signs", third[-1] == "Right-Pass9", str(third))
    _, log = vm.sh("dmesg | grep -c -e 'Right-Pass9' -e 'wrong one'; dmesg | grep -o 'nexus-splash: .*' | tail -8")
    test.check("no password in the log", log.splitlines()[0] == "0", log.replace("\n", " | "))
    # A screen program that dies while asking must leave the old way open.
    vm.sh("rm -f /run/code; (nexus-splash ask-password 'x: ' >/run/answer; echo $? >/run/code) >/dev/null 2>&1 &")
    time.sleep(0.5)
    vm.sh("pkill -KILL -f 'nexus-splash boot'; sleep 0.5")
    _, out = vm.sh("cat /run/code")
    test.check("asker fails when the splash dies, so the text prompt follows", out.strip() == "1", out)
    vm.kill()


def scenario_service(test):
    """The colour service: the person at the computer, two colours, not often."""
    vm, _ = test.boot()
    call = ("busctl --system call org.nexusos.Splash1 /org/nexusos/Splash1 org.nexusos.Splash1 "
            "SetColours ss")
    # As a program of the desktop session, which is what polkit calls active.
    live = ("runuser -u live -- env XDG_RUNTIME_DIR=/run/user/$(id -u live) "
            "systemd-run --user --quiet --collect --wait --pipe ")
    for what, script, ok in [
        ("live user sets colours", f"{live}{call} '#7CC4E8' black", True),
        ("twice within a second is refused", f"{call} '#7CC4E8' follow; {live}{call} '#7CC4E8' follow", False),
        ("a user who is not at the computer is refused", f"sleep 2; runuser -u nobody -- {call} '#FF0000' black", False),
        ("anything but colours is refused", f"sleep 2; {live}{call} '$(reboot)' black", False),
        ("a path as background is refused", f"sleep 2; {live}{call} '#FF0000' /etc/passwd", False),
    ]:
        code, out = vm.sh(f"{{ {script}; }} 2>&1")
        test.check(what, (code == 0) == ok, out.replace("\n", " | ")[-200:])
    _, out = vm.sh("cat /var/lib/nexus/splash.conf; stat -c '%a %s %n' /var/lib/nexus/splash.conf /boot/nexus-splash.img")
    test.check("the files hold what was set", "accent=#7CC4E8" in out and "background=#000000" in out,
               out.replace("\n", " | "))
    vm.kill()


def scenario_chain(test):
    """The whole start through the firmware and the ISO's own boot menu (no
    black, no text, start-up file size, time to the first picture): see
    boot_test.py. With NEXUS_INSTALLED naming a folder of install_test.py's
    disks (run it with NEXUS_KEEP=1), installed systems too."""
    runs = [(f, "dvd", test.iso, []) for f in ("bios", "uefi", "secureboot")]
    runs += [(f, "usb", test.iso, ["--throttle", "30"]) for f in ("bios", "uefi", "secureboot")]
    installed = os.environ.get("NEXUS_INSTALLED")
    if installed:
        for name, firmware in (("uefi", "uefi"), ("bios", "bios"), ("secureboot", "secureboot"), ("encrypted", "uefi")):
            disk = os.path.join(installed, name, "disk.qcow2")
            options = ["--passphrase"] if name == "encrypted" else []
            if os.path.exists(disk):
                runs.append((firmware, "disk", disk, options))
    here = os.path.dirname(os.path.abspath(__file__))
    for n, (firmware, medium, path, options) in enumerate(runs):
        label = f"{firmware} {medium} {os.path.basename(os.path.dirname(path)) if medium == 'disk' else ''} {' '.join(options)}"
        done = subprocess.run([sys.executable, "-B", os.path.join(here, "boot_test.py"), firmware, medium, path,
                               os.path.join(test.dir, str(n)), *options], capture_output=True, text=True)
        for line in done.stdout.splitlines():
            if "TIMES" in line or "[FAIL]" in line or "KNOWN" in line:
                test.note(line.strip())
        test.check(label.strip(), done.returncode == 0, done.stderr[-300:])


SCENARIOS = {
    "chain": scenario_chain,
    "main": scenario_main,
    "colours": scenario_colours,
    "hz120": lambda t: scenario_main(t, video="video=Virtual-1:1280x800@120"),
    "repeat": scenario_repeat,
    "times": scenario_times,
    "password": scenario_password,
    "service": scenario_service,
}


def main(name, iso, out, files):
    test = Test(name, out, iso, files)
    print(f"== {name}", flush=True)
    try:
        SCENARIOS[name](test)
    except Exception as e:
        test.check("the scenario ran", False, repr(e))
    print(f"{'FAIL' if test.failed else 'PASS'} {name}  (screens and logs: {test.dir})")
    return 1 if test.failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4:8]))
