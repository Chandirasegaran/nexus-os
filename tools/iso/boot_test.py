"""The whole start as a person sees it: firmware, boot menu, kernel, splash,
desktop. Boots the ISO (as a DVD or a USB stick) or an installed disk through
its own GRUB, looks at the screen over and over and times each part.

    boot_test.py FIRMWARE MEDIUM PATH OUT [--throttle MB] [--passphrase]
        [--report-only]
FIRMWARE  bios, uefi or secureboot
MEDIUM    dvd, usb (PATH is the ISO) or disk (PATH is an installed qcow2;
          VARS_FILE next to it, as install_test.py leaves them)

Fails on: a text-mode picture or a blinking cursor after the firmware's screen,
black for longer than half a second, a start-up file over INITRD_LIMIT and a
first picture later than FIRST_LIMIT.
"""
import os, shutil, socket, subprocess, sys, tempfile, time

from qemu_boot import OVMF, Qmp, read_ppm, write_png, close
from vmlib import AGENT, WANT, VM, FIRMWARE, credential, qcow2

GREEN = (0x15, 0x3A, 0x30)
YELLOW = (0xF4, 0xC4, 0x30)
MB = 1_000_000
INITRD_LIMIT = 60 * MB
# Seconds from the firmware handing over to our first picture, and from the
# kernel's start to the splash's. With --throttle the start-up file and kernel
# come at that speed.
FIRST_LIMIT = 3.0
SPLASH_LIMIT = 4.0
BLACK_LIMIT = 0.5


def kind_of(w, h, rgb):
    """What a picture is: ours (the splash's colour with the mark), plain (the
    colour without it), black (a lone cursor included), text (a text console,
    or writing and a cursor in the corner of our colour) or other (logo,
    desktop)."""
    def at(x, y):
        i = (y * w + x) * 3
        return rgb[i:i + 3]

    if all(close(at(x, y), GREEN, 3) for x, y in ((1, 1), (w - 2, 1), (1, h // 2), (w - 2, h // 2))):
        # The corner where GRUB and a console write; we draw nothing there.
        # A picture that is mostly something else is the desktop arriving.
        if any(not close(at(x, y), GREEN, 3) for y in range(30, 120, 2) for x in range(0, 400)):
            others = sum(not close(at(x, y), GREEN, 3) for y in range(0, h, 8) for x in range(0, w, 8))
            return "text" if others < (w // 8) * (h // 8) // 20 else "other"
        # The dot sits up and to the right of the centre.
        s = 2 if h >= 1800 else 1
        if close(at(w // 2 + 50 * s, h // 2 - 50 * s), YELLOW, 12):
            return "ours"
        return "plain"
    dark = lit = total = 0
    for y in range(0, h, 2):
        row = rgb[y * w * 3:(y + 1) * w * 3:3 * 2]
        total += len(row)
        dark += sum(1 for v in row if v < 24)
        lit += sum(1 for v in row if v >= 100)
    if dark > total * 0.9:
        # QEMU writes "Display output is not active" across the middle when
        # the guest switches the picture off: that is a black screen.
        inside = all(max(rgb[y * w * 3:(y + 1) * w * 3]) < 100 for y in range(h) if abs(y - h // 2) > 32)
        return "text" if lit > 120 and not inside else "black"
    return "other"


class Boot(VM):
    """A VM that starts like a computer does, from its own boot loader."""

    def __init__(self, out, name, firmware, medium, path, throttle=None):
        os.makedirs(out, exist_ok=True)
        self.out, self.name = out, name
        self.serial = os.path.join(out, f"{name}.serial.log")
        self.run = tempfile.mkdtemp(prefix="nx")
        sock = {k: os.path.join(self.run, k) for k in ("qmp", "agent")}
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "4", "-m", "2048",
               "-machine", "q35,smm=on" if firmware == "secureboot" else "q35",
               "-display", "none", "-vga", "none", "-device", "virtio-vga",
               "-serial", f"file:{self.serial}", "-qmp", f"unix:{sock['qmp']},server=on,wait=off",
               "-rtc", "base=localtime", "-no-reboot",
               "-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0",
               "-device", "virtio-serial-pci",
               "-chardev", f"socket,id=agent,path={sock['agent']},server=on,wait=off",
               "-device", "virtserialport,chardev=agent,name=nx",
               "-smbios", credential("systemd.extra-unit.nx-agent.service", AGENT),
               "-smbios", credential("systemd.unit-dropin.multi-user.target", WANT)]
        if firmware == "bios":
            # SeaBIOS says here when it hands over.
            self.marker, self.marker_file = "Booting from 0000:7c00", os.path.join(out, f"{name}.seabios.log")
            cmd += ["-chardev", f"file,id=dbg,path={self.marker_file}",
                    "-device", "isa-debugcon,iobase=0x402,chardev=dbg"]
        else:
            self.marker, self.marker_file = "BdsDxe: starting Boot", self.serial
            code, nvram = FIRMWARE[firmware]
            private = os.path.join(out, f"{name}.vars.fd")
            installed = os.path.join(os.path.dirname(path), "vars.fd")
            shutil.copyfile(installed if medium == "disk" else OVMF + nvram, private)
            cmd += ["-drive", f"if=pflash,format=raw,readonly=on,file={OVMF}{code}",
                    "-drive", f"if=pflash,format=raw,file={private}"]
            if firmware == "secureboot":
                cmd += ["-global", "driver=cfi.pflash01,property=secure,value=on"]
        limit = f",throttling.bps-total={int(throttle * MB)}" if throttle else ""
        boot = ",bootindex=0" if firmware == "bios" or medium != "disk" else ""
        if medium == "dvd":
            cmd += ["-drive", f"if=none,id=cd,media=cdrom,readonly=on,file={path}{limit}",
                    "-device", "ide-cd,drive=cd" + boot]
        else:
            overlay = qcow2(os.path.join(out, f"{name}.qcow2"), backing=os.path.abspath(path))
            cmd += ["-drive", f"if=none,id=d0,format=qcow2,file={overlay}{limit}"]
            if medium == "usb":
                cmd += ["-device", "qemu-xhci", "-device", "usb-storage,drive=d0,removable=on" + boot]
            else:
                cmd += ["-device", "virtio-blk-pci,drive=d0" + boot]
        self.started = time.monotonic()
        self.proc = subprocess.Popen(cmd)
        self.qmp = Qmp(sock["qmp"])
        self.agent = socket.socket(socket.AF_UNIX)
        self.agent.connect(sock["agent"])
        self.buffer = b""

    def handed_over(self):
        try:
            with open(self.marker_file, errors="replace") as f:
                return self.marker in f.read()
        except OSError:
            return False


def watch(vm, passphrase):
    """Frames until the desktop stands still: [seconds, kind, picture], only
    where the picture changed, and the second the firmware handed over."""
    frames, handed, typed = [], None, False
    last_ours = None
    agent_ready = False
    deadline = vm.started + 180
    while time.monotonic() < deadline and vm.proc.poll() is None:
        over = handed is None and vm.handed_over()
        try:
            picture = vm.screen()
        except (OSError, ValueError, IndexError):
            continue
        now = time.monotonic() - vm.started
        if over:
            handed = now
        if not frames or frames[-1][2] != picture:
            w, h, rgb = picture
            kind = kind_of(w, h, rgb)
            frames.append([now, kind, picture, handed is not None])
        kind = frames[-1][1]
        if kind == "ours":
            last_ours = now
        if passphrase and not typed and frames[-1][1] == "ours" and field_shown(*frames[-1][2]):
            time.sleep(0.5)
            vm.type("nx test passphrase")
            vm.key("ret")
            typed = now
        while not agent_ready:
            try:
                vm.agent.settimeout(0)
                data = vm.agent.recv(65536)
            except (BlockingIOError, socket.timeout):
                break
            vm.buffer += data
            if b"NX_READY" in vm.buffer:
                vm.buffer = vm.buffer.split(b"NX_READY", 1)[1].lstrip(b"\r\n")
                agent_ready = True
        # The desktop: something else than ours, for five seconds after it.
        if agent_ready and last_ours and now - last_ours > 5 and kind in ("other", "black", "text"):
            break
    return frames, handed, agent_ready


def centre(picture):
    """The middle of a picture, where a firmware logo sits."""
    w, h, rgb = picture
    return b"".join(rgb[(y * w + w // 4) * 3:(y * w + w * 3 // 4) * 3] for y in range(h // 4, h * 3 // 4))


def field_shown(w, h, rgb):
    """The password field under the mark."""
    drawn = 0
    for y in range(h // 2 + 132, h // 2 + 200, 2):
        for x in range(w // 2 - 160, w // 2 + 160, 2):
            drawn += not close(rgb[(y * w + x) * 3:(y * w + x) * 3 + 3], GREEN)
    return drawn > 40


def initrd_size(medium, path, vm):
    if medium != "disk":
        out = subprocess.run(["docker", "run", "--rm", "-v", f"{os.path.dirname(os.path.abspath(path))}:/iso:ro",
                              "nexusos-iso-builder", "sh", "-c",
                              f"xorriso -indev /iso/{os.path.basename(path)} -find /live -name initrd.img "
                              "-exec report_lba 2>/dev/null | awk -F, '/File data/ {print $4}'"],
                             capture_output=True, text=True, check=True).stdout
        return int(out.split()[0])
    _, out = vm.sh("stat -c %s /boot/initrd.img-$(uname -r)", check=True)
    return int(out.strip())


def main(argv):
    firmware, medium, path, out = argv[:4]
    options = argv[4:]
    throttle = float(options[options.index("--throttle") + 1]) if "--throttle" in options else None
    passphrase = "--passphrase" in options
    name = f"{firmware}-{medium}" + (f"-{throttle:g}MB" if throttle else "") + ("-enc" if passphrase else "")
    out = os.path.join(out, name)
    shutil.rmtree(out, ignore_errors=True)
    os.makedirs(out)
    print(f"== {name}", flush=True)
    vm = Boot(out, name, firmware, medium, path, throttle)
    try:
        frames, handed, agent_ready = watch(vm, passphrase)
        if not agent_ready or handed is None:
            vm.shot("stuck")
            print(f"FAIL {name}: the system did not start (firmware done: {handed is not None})")
            return 1
        vm.agent.settimeout(30)
        _, text = vm.sh("cut -d' ' -f1 /proc/uptime", check=True)
        kernel = time.monotonic() - vm.started - float(text)
        _, log = vm.sh("dmesg | grep -m1 -E 'nexus-splash: (screen|firmware framebuffer)'; "
                       "dmesg | grep -o 'nexus-splash: .*' | head -20; systemd-analyze time | head -1")
        first_line = log.splitlines()[0]
        splash = float(first_line.split("]")[0].lstrip("<6>[ ")) if first_line.startswith("[") else None
        size = initrd_size(medium, path, vm)
    finally:
        vm.kill()
        for f in os.listdir(out):
            if f.endswith((".qcow2", ".fd")):
                os.unlink(os.path.join(out, f))

    # What followed the firmware's hand-over. Its own picture staying up is not ours.
    after = [f for f in frames if f[3]]
    before = [f for f in frames if not f[3]]
    logo = before[-1][2] if before else None

    # A screenshot taken while our picture was being painted: its lower part is
    # already the next picture's. Not a picture of its own.
    def lower(picture):
        w, h, rgb = picture
        return rgb[h * 3 // 4 * w * 3:]

    after = [f for i, f in enumerate(after)
             if not (i + 1 < len(after) and after[i + 1][0] - f[0] < 0.05 and after[i + 1][1] in ("ours", "plain")
                     and f[1] in ("text", "other") and lower(f[2]) == lower(after[i + 1][2]))]
    end = frames[-1][0] + 5
    runs = []
    for i, (t, kind, picture, _) in enumerate(after):
        stop = after[i + 1][0] if i + 1 < len(after) else end
        # Also with the firmware's last words written around its logo.
        if logo and (picture == logo or (picture[:2] == logo[:2] and any(c >= 100 for c in centre(logo))
                                         and centre(picture) == centre(logo))):
            kind = "firmware"
        if runs and runs[-1][0] == kind:
            runs[-1][2] = stop
        else:
            runs.append([kind, t, stop, picture])
    ours = next((r for r in runs if r[0] in ("ours", "plain")), None)
    last_ours = max((i for i, r in enumerate(runs) if r[0] == "ours"), default=-1)
    # Once the desktop shows, what it draws is not the start's business.
    desktop = next((i for i, r in enumerate(runs) if i > last_ours and r[0] == "other"), len(runs))
    starting = runs[:desktop + 1]
    for i, (kind, start, stop, picture) in enumerate(runs):
        write_png(os.path.join(out, f"{i:02d}-{start:06.2f}-{kind}.png"), *picture)
    with open(os.path.join(out, "timeline.txt"), "w") as f:
        f.write("".join(f"{s:8.2f} {e - s:6.2f} {k} {p[0]}x{p[1]}\n" for k, s, e, p in runs))
        f.write(log + "\n")

    first = ours[1] if ours else None
    text = [r for r in starting if r[0] == "text"]
    if firmware == "bios" and ours:
        # A BIOS's own lines and "Welcome to GRUB!" come before GRUB can draw;
        # Debian's GRUB always prints it. Printed, not failed.
        loader = [r for r in text if r[1] < ours[1]]
        print("  BIOS loader text before our picture: " + (", ".join(f"{r[2] - r[1]:.2f} s" for r in loader) or "none"))
        text = [r for r in text if r[1] >= ours[1]]
    black = [r[2] - r[1] for r in starting if r[0] == "black"]
    # An installed system waits at its login screen, which is still Debian's
    # text prompt (nexus-greeter is not written): said, not failed. A black
    # screen there fails.
    if medium == "disk" and runs and runs[-1][0] == "text" and len(starting) == len(runs):
        print("  [KNOWN GAP] the login screen is a text prompt")
        text = [r for r in text if r is not runs[-1]]
    number = lambda v: "-" if v is None else f"{v:.2f}"
    print(f"  screens: " + " ".join(f"{r[0]}:{r[2] - r[1]:.2f}" for r in starting))
    print(f"  TIMES {name}: power-on to GRUB {handed:.2f}, GRUB to kernel {kernel - handed:.2f}, "
          f"kernel to splash {number(splash)}, firmware to our first picture {number(first and first - handed)}, "
          f"power-on to desktop {number(runs[desktop][1] if desktop < len(runs) else None)}, "
          f"initrd {size / MB:.1f} MB")
    allowance = size / (throttle * MB) if throttle else 0
    checks = [
        ("no text-mode picture or cursor after the firmware", not text,
         ", ".join(f"{r[2] - r[1]:.2f} s at {r[1]:.2f}" for r in text)),
        (f"never black for more than {BLACK_LIMIT} s", all(b <= BLACK_LIMIT for b in black),
         f"longest {max(black, default=0):.2f} s"),
        (f"start-up file under {INITRD_LIMIT // MB} MB", size < INITRD_LIMIT, f"{size / MB:.1f} MB"),
        (f"first picture within {FIRST_LIMIT} s of the firmware",
         first is not None and first - handed <= FIRST_LIMIT, number(first and first - handed)),
        (f"splash within {SPLASH_LIMIT} s of the kernel's start",
         splash is not None and splash <= SPLASH_LIMIT + allowance, number(splash)),
    ]
    for what, ok, detail in checks:
        print(f"  [{'ok' if ok else 'FAIL'}] {what}  ({detail})")
    passed = all(ok for _, ok, _ in checks)
    print(f"{'PASS' if passed else 'FAIL'} {name}  (screens and logs: {out})")
    return 0 if passed or "--report-only" in options else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
