"""Drive NexusOS in QEMU for the installer tests.

Nothing here needs a change to the shipped image: the guest agent is a unit
passed in as a systemd credential over SMBIOS, which only the owner of the
virtual machine can set. It talks over a virtio serial port.
"""
import base64, hashlib, json, os, shutil, socket, subprocess, tempfile, time

from qemu_boot import OVMF, Qmp, read_ppm, write_png, close, GREEN

AGENT = r"""[Unit]
Description=Installer test agent
[Service]
Type=exec
ExecStart=/bin/bash -c 'modprobe virtio_console; for i in $$(seq 300); do [ -e /dev/virtio-ports/nx ] && break; sleep 0.1; done; exec 3<>/dev/virtio-ports/nx; echo NX_READY >&3; while IFS= read -r line <&3; do printf %%s "$$line" | base64 -d >/run/nx.sh; bash /run/nx.sh </dev/null >&3 2>&1; echo "NX_EXIT $$?" >&3; done'
"""
WANT = "[Unit]\nWants=nx-agent.service\n"

FIRMWARE = {
    "uefi": ("OVMF_CODE_4M.fd", "OVMF_VARS_4M.fd"),
    "secureboot": ("OVMF_CODE_4M.secboot.fd", "OVMF_VARS_4M.ms.fd"),
}

KEYS = {" ": "spc", "-": "minus", "=": "equal", ".": "dot", "/": "slash", ",": "comma",
        ";": "semicolon", "'": "apostrophe", "\\": "backslash", "\n": "ret"}
SHIFTED = {"_": "minus", ">": "dot", "<": "comma", '"': "apostrophe", "$": "4", "|": "backslash",
           "!": "1", "&": "7", "*": "8", "(": "9", ")": "0", "{": "bracket_left", "}": "bracket_right",
           ":": "semicolon", "~": "grave_accent", "?": "slash", "%": "5", "@": "2", "#": "3"}


def credential(name, text):
    return f"type=11,value=io.systemd.credential.binary:{name}={base64.b64encode(text.encode()).decode()}"


def qcow2(path, size=None, backing=None):
    if os.path.exists(path):
        os.unlink(path)
    cmd = ["qemu-img", "create", "-q", "-f", "qcow2"]
    if backing:
        cmd += ["-b", backing, "-F", "raw" if backing.endswith(".iso") else "qcow2"]
    subprocess.run(cmd + [path] + ([size] if size else []), check=True)
    return path


def untouched(overlay):
    """(no cluster was ever written, content equals the backing image)."""
    mapped = json.loads(subprocess.run(["qemu-img", "map", "--output=json", overlay],
                                       check=True, capture_output=True, text=True).stdout)
    written = sum(m["length"] for m in mapped if m["depth"] == 0 and m.get("present", True))
    info = json.loads(subprocess.run(["qemu-img", "info", "--output=json", overlay],
                                     check=True, capture_output=True, text=True).stdout)
    same = subprocess.run(["qemu-img", "compare", "-q", overlay, info["full-backing-filename"]]).returncode == 0
    return written, same


def same_bytes(overlay, base, offset, size):
    """Whether this range of the disk `overlay` (made on `base`) is as it was:
    what was never written reads from `base` by construction, and every piece
    that was written is read from both and compared by SHA-256."""
    def output(*cmd):
        return json.loads(subprocess.run(["qemu-img", *cmd, "--output=json", overlay],
                                         check=True, capture_output=True, text=True).stdout)

    assert os.path.realpath(output("info")["full-backing-filename"]) == os.path.realpath(base), base
    spec = "driver=raw,offset={},size={},file.driver=qcow2,file.file.filename={}"
    with tempfile.TemporaryDirectory(dir=os.path.dirname(overlay)) as d:
        piece = os.path.join(d, "piece")

        def checksum(image, at, n):
            subprocess.run(["qemu-img", "convert", "-O", "raw", "--image-opts", spec.format(at, n, image), piece],
                           check=True)
            return sha256(piece)

        for extent in output("map"):
            at = max(extent["start"], offset)
            end = min(extent["start"] + extent["length"], offset + size)
            if extent["depth"] != 0:
                continue
            while at < end:
                n = min(end - at, 64 << 20)
                if checksum(overlay, at, n) != checksum(base, at, n):
                    return False
                at += n
    return True


class VM:
    def __init__(self, out, name, firmware, disks, iso=None, vars_file=None, usb_iso=None,
                 payload=None, throttle=None, agent=True,
                 gpu="virtio-vga", sector=512, tablet=False, forward=None):
        os.makedirs(out, exist_ok=True)
        self.out, self.name = out, name
        self.serial = os.path.join(out, f"{name}.serial.log")
        self.run = tempfile.mkdtemp(prefix="nx")
        sock = {k: os.path.join(self.run, k) for k in ("qmp", "agent")}
        # A bootindex makes OVMF drop other NVRAM entries (such as Windows), so
        # it is only used on a machine whose NVRAM is still blank.
        blank = firmware == "bios" or not os.path.exists(vars_file)
        cmd = ["qemu-system-x86_64", "-enable-kvm", "-cpu", os.environ.get("NEXUS_VM_CPU", "host"), "-smp", "4", "-m", "2048",
               "-machine", "q35,smm=on" if firmware == "secureboot" else "q35",
               "-display", "none", "-vga", "none",
               "-device", gpu + (",xres={},yres={}".format(*os.environ["NEXUS_VM_RES"].split("x")) if os.environ.get("NEXUS_VM_RES") else ""),
               "-serial", f"file:{self.serial}", "-qmp", f"unix:{sock['qmp']},server=on,wait=off",
               "-rtc", "base=localtime", "-no-reboot",
               "-netdev", "user,id=n0" + (",hostfwd=tcp:127.0.0.1:{}-:{}".format(*forward) if forward else ""), "-device", "virtio-net-pci,netdev=n0",
               "-device", "virtio-serial-pci",
               "-chardev", f"socket,id=agent,path={sock['agent']},server=on,wait=off",
               "-device", "virtserialport,chardev=agent,name=nx"]
        if firmware != "bios":
            code, nvram = FIRMWARE[firmware]
            if not os.path.exists(vars_file):
                shutil.copyfile(OVMF + nvram, vars_file)
            cmd += ["-drive", f"if=pflash,format=raw,readonly=on,file={OVMF}{code}",
                    "-drive", f"if=pflash,format=raw,file={vars_file}"]
            if firmware == "secureboot":
                cmd += ["-global", "driver=cfi.pflash01,property=secure,value=on"]
        boot = 0
        if iso:
            cmd += ["-drive", f"if=none,id=cd,media=cdrom,readonly=on,file={iso}",
                    "-device", "ide-cd,drive=cd" + (f",bootindex={boot}" if blank else "")]
            boot += 1
        if usb_iso:
            cmd += ["-device", "qemu-xhci", "-drive", f"if=none,id=usb,format=qcow2,file={usb_iso}",
                    "-device", f"usb-storage,drive=usb,removable=on,bootindex={boot}"]
            boot += 1
        for i, disk in enumerate(disks):
            limit = f",throttling.bps-total={throttle}" if throttle else ""
            cmd += ["-drive", f"if=none,id=d{i},format=qcow2,discard=unmap,detect-zeroes=unmap,file={disk}{limit}",
                    "-device", f"virtio-blk-pci,drive=d{i},logical_block_size={sector},physical_block_size={sector}"]
        if tablet:
            cmd += ["-device", "virtio-tablet-pci"]
        if payload:
            cmd += ["-fsdev", f"local,id=p,path={payload},security_model=none,readonly=on",
                    "-device", "virtio-9p-pci,fsdev=p,mount_tag=nxp"]
        if agent:
            cmd += ["-smbios", credential("systemd.extra-unit.nx-agent.service", AGENT),
                    "-smbios", credential("systemd.unit-dropin.multi-user.target", WANT)]
        self.proc = subprocess.Popen(cmd)
        self.qmp = Qmp(sock["qmp"])
        self.agent = None
        if agent:
            self.agent = socket.socket(socket.AF_UNIX)
            self.agent.connect(sock["agent"])
        self.buffer = b""
        self.started = time.monotonic()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.kill()

    def kill(self):
        """Also the power cut of the tests: QEMU dies at once."""
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()
        shutil.rmtree(self.run, ignore_errors=True)

    def line(self, deadline):
        while b"\n" not in self.buffer:
            left = deadline - time.monotonic()
            if left <= 0 or self.proc.poll() is not None:
                raise TimeoutError(f"{self.name}: no answer from the guest")
            self.agent.settimeout(min(left, 1))
            try:
                data = self.agent.recv(65536)
            except socket.timeout:
                continue
            if not data:
                raise ConnectionError(f"{self.name}: the guest went away")
            self.buffer += data
        line, self.buffer = self.buffer.split(b"\n", 1)
        return line.decode("utf-8", "replace").rstrip("\r")

    def ready(self, limit=150):
        deadline = time.monotonic() + limit
        try:
            while self.line(deadline) != "NX_READY":
                pass
        except TimeoutError:
            self.shot("no-agent")
            raise
        return time.monotonic() - self.started

    def sh(self, script, limit=120, each=None, check=False):
        """Runs a script as root in the guest. Returns (status, output)."""
        self.agent.settimeout(30)
        self.agent.sendall(base64.b64encode(script.encode()) + b"\n")
        deadline, out = time.monotonic() + limit, []
        while True:
            line = self.line(deadline)
            if line.startswith("NX_EXIT "):
                status, text = int(line.split()[1]), "\n".join(out)
                with open(os.path.join(self.out, f"{self.name}.commands.log"), "a") as f:
                    f.write(f"$ {script}\n{text}\n-> {status}\n")
                if check and status:
                    raise RuntimeError(f"guest command failed ({status}): {script}\n{text[-2000:]}")
                return status, text
            out.append(line)
            if each:
                each(line)

    def screen(self):
        ppm = os.path.join(self.run, "s.ppm")
        self.qmp.cmd("screendump", filename=ppm)
        return read_ppm(ppm)

    def move(self, x, y):
        """Puts the pointer at a point of the screen (needs `tablet=True`)."""
        w, h, _ = self.screen()
        self.qmp.cmd("input-send-event", events=[{"type": "abs", "data": {"axis": "x", "value": x * 32767 // w}},
                                                 {"type": "abs", "data": {"axis": "y", "value": y * 32767 // h}}])

    def click(self, x, y):
        """A click at a point of the screen (needs `tablet=True`)."""
        w, h, _ = self.screen()
        at = [{"type": "abs", "data": {"axis": "x", "value": x * 32767 // w}},
              {"type": "abs", "data": {"axis": "y", "value": y * 32767 // h}}]
        self.qmp.cmd("input-send-event", events=at)
        time.sleep(0.2)
        for down in (True, False):
            self.qmp.cmd("input-send-event", events=[{"type": "btn", "data": {"down": down, "button": "left"}}])
            time.sleep(0.15)

    def shot(self, label):
        path = os.path.join(self.out, f"{label}.png")
        write_png(path, *self.screen())
        return path

    def key(self, *keys):
        self.qmp.cmd("send-key", keys=[{"type": "qcode", "data": k} for k in keys], **{"hold-time": 40})
        time.sleep(0.09)

    def type(self, text):
        for c in text:
            if c in SHIFTED:
                self.key("shift", SHIFTED[c])
            elif c.isupper():
                self.key("shift", c.lower())
            else:
                self.key(KEYS.get(c, c))

    def log(self):
        try:
            with open(self.serial, errors="replace") as f:
                return f.read()
        except OSError:
            return ""

    def wait_serial(self, text, limit=60):
        end = time.monotonic() + limit
        while time.monotonic() < end and self.proc.poll() is None:
            if text in self.log():
                return True
            time.sleep(0.3)
        return False

    def wait_screen(self, test, limit=90):
        end = time.monotonic() + limit
        while time.monotonic() < end:
            try:
                picture = self.screen()
                if test(*picture):
                    return picture
            except (OSError, ValueError, IndexError):
                pass
            time.sleep(0.5)
        return None


def passphrase_prompt(w, h, rgb):
    """The splash with the password field (prompt.png, under the mark). The
    boot menu has the same green and text there, but key help at the bottom,
    where the splash has nothing."""
    if not close(rgb[0:3], GREEN):
        return False
    for y in range(h - 50, h - 14, 2):
        for x in range(w // 2 - 200, w // 2 + 200, 2):
            if not close(rgb[(y * w + x) * 3:(y * w + x) * 3 + 3], GREEN):
                return False
    drawn = 0
    for y in range(h // 2 + 132, h // 2 + 200, 2):
        for x in range(w // 2 - 160, w // 2 + 160, 2):
            drawn += not close(rgb[(y * w + x) * 3:(y * w + x) * 3 + 3], GREEN)
    return drawn > 40


def login_screen(w, h, rgb):
    """Our login or lock screen: the initial in its accent circle and the
    field's accent border, in the middle (default accent)."""
    drawn = 0
    for y in range(h * 2 // 5, h * 3 // 4, 2):
        for x in range(w // 2 - 200, w // 2 + 200, 2):
            drawn += close(rgb[(y * w + x) * 3:(y * w + x) * 3 + 3], (0xF4, 0xC4, 0x30))
    return drawn > 400


def sha256(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()
