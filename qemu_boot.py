"""One boot of the ISO in QEMU. Started by test-boot.sh."""
import json, os, shutil, socket, struct, subprocess, sys, tempfile, time, zlib

LIMIT = 90  # seconds per boot
GREEN, YELLOW = (0x15, 0x3A, 0x30), (0xF4, 0xC4, 0x30)
OVMF = "/usr/share/OVMF/"


def read_ppm(path):
    with open(path, "rb") as f:
        data = f.read()
    head = data.split(maxsplit=4)
    w, h = int(head[1]), int(head[2])
    return w, h, data[len(data) - w * h * 3:]


def write_png(path, w, h, rgb):
    def chunk(tag, body):
        return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body))

    rows = b"".join(b"\0" + rgb[y * w * 3:(y + 1) * w * 3] for y in range(h))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b""))


def close(pixel, colour, slack=6):
    return all(abs(a - b) <= slack for a, b in zip(pixel, colour))


def splash_amount(w, h, rgb):
    """None if this is not the splash, else how many mark pixels are drawn."""
    if not all(close(rgb[i:i + 3], GREEN) for i in (0, (w - 1) * 3, (w * h - 1) * 3)):
        return None
    drawn = yellow = 0
    for y in range(h // 2 - 96, h // 2 + 96):
        for x in range(w // 2 - 96, w // 2 + 96):
            p = rgb[(y * w + x) * 3:(y * w + x) * 3 + 3]
            drawn += not close(p, GREEN)
            yellow += close(p, YELLOW, 24)
    return drawn if yellow else None


class Qmp:
    def __init__(self, path):
        self.sock = socket.socket(socket.AF_UNIX)
        for _ in range(100):
            try:
                self.sock.connect(path)
                break
            except OSError:
                time.sleep(0.1)
        self.file = self.sock.makefile("rw")
        self.file.readline()
        self.cmd("qmp_capabilities")

    def cmd(self, name, **args):
        self.file.write(json.dumps({"execute": name, "arguments": args}) + "\n")
        self.file.flush()
        while True:
            line = self.file.readline()
            if not line:
                raise ConnectionError("QEMU closed the control socket")
            reply = json.loads(line)
            if "return" in reply or "error" in reply:
                return reply


def main(mode, iso, out):
    shutil.rmtree(out, ignore_errors=True)
    os.makedirs(out)
    serial = os.path.join(out, "serial.log")
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        sock, ppm = os.path.join(tempfile.gettempdir(), f"nx{os.getpid()}.qmp"), os.path.join(tmp, "s.ppm")
        machine = "q35,smm=on" if mode == "secureboot" else "q35"
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "4", "-m", "2048",
               "-machine", machine, "-display", "none", "-vga", "none", "-device", "virtio-vga",
               "-serial", f"file:{serial}", "-qmp", f"unix:{sock},server=on,wait=off",
               "-cdrom", iso, "-boot", "d", "-rtc", "base=localtime", "-no-reboot",
               "-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0",
               "-smbios", "type=11,value=io.systemd.credential:nexus.test=1"]
        if mode in ("uefi", "secureboot"):
            code, nvram = (("OVMF_CODE_4M.secboot.fd", "OVMF_VARS_4M.ms.fd") if mode == "secureboot"
                           else ("OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd"))
            private = os.path.join(tmp, "vars.fd")
            shutil.copyfile(OVMF + nvram, private)
            cmd += ["-drive", f"if=pflash,format=raw,readonly=on,file={OVMF}{code}",
                    "-drive", f"if=pflash,format=raw,file={private}"]
            if mode == "secureboot":
                cmd += ["-global", "driver=cfi.pflash01,property=secure,value=on"]
        start = time.monotonic()
        vm = subprocess.Popen(cmd)
        reached, splashes, last, log, samples = None, [], None, "", []
        try:
            qmp = Qmp(sock)
            while time.monotonic() - start < LIMIT and vm.poll() is None:
                time.sleep(0.25)
                qmp.cmd("screendump", filename=ppm)
                now = time.monotonic() - start
                try:
                    last = read_ppm(ppm)
                    amount = splash_amount(*last)
                except (OSError, ValueError, IndexError):
                    amount = None
                if amount is not None:
                    samples.append(f"{now:.2f} {amount}")
                if amount is not None and (not splashes or amount != splashes[-1][1]):
                    write_png(os.path.join(out, f"splash-{len(splashes):02d}.png"), *last)
                    splashes.append((now, amount))
                with open(serial, errors="replace") as f:
                    log = f.read()
                if reached is None and "NEXUS_LIVE_REACHED" in log:
                    reached = now
                if "NEXUS_REPORT_END" in log or "NEXUS_NOT_REACHED" in log:
                    break
            qmp.cmd("screendump", filename=ppm)
            write_png(os.path.join(out, "after-boot.png"), *read_ppm(ppm))
        finally:
            vm.kill()
            vm.wait()
            if os.path.exists(sock):
                os.unlink(sock)

    with open(os.path.join(out, "splash-samples.txt"), "w") as f:
        f.write("\n".join(samples) + "\n")

    report = [l.strip() for l in log.splitlines() if l.startswith("NEXUS_")]
    print(f"== {mode}: {iso}")
    for line in report:
        print("  " + line)
    if reached is not None:
        print(f"  power-on to live session report: {reached:.1f} s (includes 3 s boot menu and 8 s settle)")
    if splashes:
        print(f"  splash: {len(splashes)} different pictures, {splashes[0][0]:.1f} s to {splashes[-1][0]:.1f} s")
    checks = {
        "live session reached": any(l.startswith("NEXUS_LIVE_REACHED user=live") for l in report),
        "no failed units": "NEXUS_FAILED_UNITS=0" in report,
        "RTC in local time": "NEXUS_TIMEDATECTL RTC in local TZ: yes" in report,
        "boot splash seen": bool(splashes) and any(l.startswith("NEXUS_SPLASH ") and l != "NEXUS_SPLASH 0 screens" for l in report),
        "live user has sudo": "NEXUS_LIVE_SUDO=yes" in report,
    }
    if mode == "secureboot":
        checks["Secure Boot on"] = "NEXUS_SECUREBOOT SecureBoot enabled" in report
    for name, ok in checks.items():
        print(f"  [{'ok' if ok else 'FAIL'}] {name}")
    passed = all(checks.values())
    print(f"{'PASS' if passed else 'FAIL'} {mode}  (screens and serial log: {out})")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:4]))
