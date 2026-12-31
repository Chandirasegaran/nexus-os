"""Going back to a restore point, for real: GRUB, the start-up file, systemd and
dpkg in a virtual machine, driven over its serial port. Run by
tools/iso/restore-mini.sh, which makes the disk.

  python3 -I restore_mini_test.py DISK.img LOG
"""
import os, re, select, subprocess, sys, time

disk, log_path = sys.argv[1], sys.argv[2]
log = open(log_path, "ab")
# Without KVM a start takes minutes.
SLOW = 1 if os.path.exists("/dev/kvm") else 4


class Machine:
    def __init__(self):
        self.starts = 0
        self.seen = ""
        self.count = 0
        self.start()

    def start(self):
        """Switch the machine on. It ends at every restart (-no-reboot) and is
        switched on again: after a reset inside QEMU nothing more arrives on
        the serial port."""
        self.starts += 1
        if self.starts > 20:
            raise SystemExit(f"FAIL: the machine keeps restarting; see {log_path}")
        cmd = ["qemu-system-x86_64", "-m", "2048", "-smp", "2", "-nographic", "-nic", "none",
               "-no-reboot",
               "-drive", f"file={disk},format=raw,if=virtio"]
        if os.path.exists("/dev/kvm"):
            cmd += ["-enable-kvm", "-cpu", "host"]
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  stderr=subprocess.STDOUT)

    def wait(self, pattern, seconds=300):
        """Wait for `pattern` in what has not been matched yet."""
        end = time.time() + seconds * SLOW
        while True:
            found = re.search(pattern, self.seen)
            if found:
                before, self.seen = self.seen[:found.end()], self.seen[found.end():]
                return before, found
            left = end - time.time()
            if left <= 0:
                raise SystemExit(f"FAIL: no {pattern!r} within {seconds * SLOW} s; see {log_path}")
            if select.select([self.p.stdout], [], [], min(left, 5))[0]:
                data = os.read(self.p.stdout.fileno(), 65536)
                if not data:
                    if self.p.wait() != 0:
                        raise SystemExit(f"FAIL: the machine ended; see {log_path}")
                    self.start()
                    continue
                log.write(data)
                log.flush()
                self.seen += data.decode("utf-8", "replace")

    def send(self, text):
        self.p.stdin.write(text.encode())
        self.p.stdin.flush()

    def shell(self):
        """A root shell on the serial port, once the computer is up."""
        self.wait(r"NX-LOGIN[^\n]*\n", 420)
        # Right after signing in, what is sent can be lost while the port is
        # set up: ask until something answers.
        for _ in range(12 * SLOW):
            time.sleep(3)
            self.send("\necho NXREADY-''$((6*7))\n")
            try:
                self.wait(r"NXREADY-42", 10)
                break
            except SystemExit:
                continue
        self.run("PS1= PS2=; stty -echo cols 200; dmesg -n 1; true")

    def run(self, command, seconds=300, ok=True):
        self.count += 1
        tag = f"NX{self.count}"
        # The tag is put together by the shell, so that an echo of the typed
        # line is not taken for the answer.
        self.send(f"echo {tag}-''BEGIN; {command}\necho {tag}-''END $?\n")
        self.wait(rf"{tag}-BEGIN\r?\n", seconds)
        text, found = self.wait(rf"{tag}-END (\d+)\r?\n", seconds)
        text = text[:text.rfind(f"{tag}-END")].replace("\r", "")
        if ok and found.group(1) != "0":
            raise SystemExit(f"FAIL: {command}: exit {found.group(1)}\n{text}")
        return text.strip()

    def reboot(self):
        """Restart from inside. The shell may be gone before it can answer."""
        self.send("sync; systemctl reboot\n")

    def check(self, command, want, what):
        got = self.run(command, ok=False)
        if not re.search(want, got):
            raise SystemExit(f"FAIL: {what}: {command} gave:\n{got}")
        print(f"PASS: {what}", flush=True)

    def stop(self):
        self.p.kill()
        self.p.wait()


def version(vm):
    return vm.run("dpkg-query -W -f='${Version}' nexusos")


def install(vm, v):
    """As Settings does it: through nexus-appd, which makes the point."""
    token = vm.run(f"/usr/libexec/nexus-appd inspect /root/debs/nexusos_{v}.deb | "
                   "sed -n 's/.*\"token\":\"\\([^\"]*\\)\".*/\\1/p'")
    vm.run(f"/usr/libexec/nexus-appd run '{{\"InstallDeb\":\"{token}\"}}'", 900)


def mine(vm, what):
    vm.check("cat /home/asha/letter", "^Dear diary, after the update$", f"{what}: a file in /home is as the person left it")
    vm.check("getent passwd ravi && test -d /home/ravi && su ravi -c 'echo can-sign-in'", "can-sign-in",
             f"{what}: an account made after the update is still there")
    vm.check("cat /usr/local/bin/mine", "^built by hand$", f"{what}: /usr/local stays")


def first_start(vm):
    """The serial console signs in while it still runs; the login screen waits."""
    vm.run("systemctl start nexus-restore-first 2>&1", 1200)


def gone_back(vm, what):
    first_start(vm)
    vm.check("dpkg-query -W -f='${Version}' nexusos", "^0.1.1$", f"{what}: NexusOS 0.1.1 again")
    vm.check("cat /usr/bin/nx-prog /etc/nx.conf", "program 0.1.1\nsetting 0.1.1", f"{what}: /usr and /etc are the old ones")
    vm.check("stat -c '%a %u' /usr/bin/nx-suid /usr/bin/su /usr/bin/mount", "^4755 0\n4755 0\n4755 0$",
             f"{what}: setuid programs keep their rights")
    vm.check("test ! -e /var/lib/nexus/restore/went && echo done", "done", f"{what}: the first start finished")
    vm.check("cat /var/lib/nexus/apps/restore-went.json", '"back":true,"version":"0.1.1"', f"{what}: the notice is left")
    vm.check("cat /var/lib/nexus/apps/restore-held", "0.1.2", f"{what}: 0.1.2 does not install by itself")
    vm.check("dpkg --audit && dpkg --verify nexusos && echo sound", "sound", f"{what}: dpkg finds its files whole")
    mine(vm, what)


vm = Machine()
started = time.time()
try:
    vm.shell()
    print("PASS: the machine starts", flush=True)
    vm.run("update-grub 2>&1 | tail -3")
    vm.run("dpkg -i /root/debs/nexusos_0.1.1.deb 2>&1 | tail -5", 900)
    vm.run("useradd -m asha && echo 'Dear diary' >/home/asha/letter && mkdir -p /usr/local/bin && echo 'built by hand' >/usr/local/bin/mine")
    vm.reboot()

    vm.shell()
    install(vm, "0.1.2")
    vm.check("dpkg-query -W -f='${Version}' nexusos", "^0.1.2$", "the update installs")
    vm.check("ls /var/lib/nexus/restore /boot/nexus-restore/1/boot; cat /boot/nexus-restore/1/title", "Go back to NexusOS 0.1.1", "a restore point was made first")
    vm.check("grep -A8 nexus-restore-1 /boot/grub/grub.cfg", r"nexus\.restore=1", "the boot menu has Go back")
    vm.check("! grep -A8 nexus-restore-1 /boot/grub/grub.cfg | grep -E ' (quiet|splash)( |$)' && echo shown", "shown", "its start shows what happens")
    vm.check("grub-editenv /boot/grub/grubenv list", "nexus_trial=0", "the next starts are watched")
    vm.check("stat -c %h /usr/bin/nx-prog /var/lib/nexus/restore/1/tree/usr/bin/true", "^1\n2$", "unchanged files are shared, new ones are not")
    vm.run("useradd -m ravi && echo 'Dear diary, after the update' >/home/asha/letter")

    # Back from Settings: asked for now, done at the next start.
    vm.run("/usr/libexec/nexus-appd restore-go 1 back", 600)
    vm.reboot()
    vm.wait(r"Looking at the restore point", 420)
    vm.wait(r"Done\. Your files were not changed\.", 600)
    vm.shell()
    gone_back(vm, "from Settings")

    vm.run("/usr/libexec/nexus-appd restore-go 1 forward", 600)
    vm.reboot()
    vm.shell()
    first_start(vm)
    vm.check("dpkg-query -W -f='${Version}' nexusos; echo; cat /usr/bin/nx-prog /etc/nx.conf", "0.1.2\nprogram 0.1.2\nsetting 0.1.2", "going forward gives the newer system")
    vm.check("stat -c %a /usr/bin/nx-suid /usr/bin/su", "^4755\n4755$", "with its setuid programs whole")
    mine(vm, "forward")

    # A new version that does not start at all: no C library.
    vm.run("grub-editenv /boot/grub/grubenv set nexus_trial=0; sync")
    vm.send("echo 1 >/proc/sys/kernel/sysrq; sync; rm /usr/lib/x86_64-linux-gnu/libc.so.6; "
            "echo s >/proc/sysrq-trigger; read -t 5 x; echo b >/proc/sysrq-trigger\n")
    # Two starts that end in a panic.
    for n in (1, 2):
        vm.wait(r"Kernel panic", 420)
        print(f"PASS: bad start {n} of the broken system", flush=True)
    vm.wait(r"Go back to NexusOS 0\.1\.1", 120)
    # It waits: nothing starts by itself.
    time.sleep(30 * SLOW)
    if select.select([vm.p.stdout], [], [], 0)[0]:
        vm.seen += os.read(vm.p.stdout.fileno(), 65536).decode("utf-8", "replace")
    if re.search(r"Linux version|Looking at", vm.seen):
        raise SystemExit("FAIL: the menu went on by itself")
    print("PASS: the third start shows the menu and waits", flush=True)
    # Enter takes what is chosen: it must be "Go back".
    vm.send("\r")
    vm.wait(r"Looking at the restore point", 420)
    print("PASS: Go back was chosen already", flush=True)
    vm.wait(r"Done\. Your files were not changed\.", 600)
    vm.shell()
    gone_back(vm, "from the boot menu, after a system that did not start")
    print(f"ALL PASS in {int(time.time() - started)} s", flush=True)
finally:
    vm.stop()
