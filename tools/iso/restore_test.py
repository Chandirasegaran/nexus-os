"""Going back after a bad update, on a NexusOS installed from a released ISO.

  tools/iso/restore-test.sh ISO [plain|encrypted]...

The released system is installed by its own installer, this branch's package
is put on it, and a broken "next version" is installed through nexus-appd, which
makes the restore point. Then the computer goes back, with power cuts in the
middle, and /home is compared byte for byte.

plain      one ext4 partition: go back from the boot menu after a system that no
           longer starts, forward, back from Settings, and back while the
           running kernel is one the old system never had
encrypted  LUKS with its own /boot: back from Settings

A power cut here is QEMU killed at once: what the guest had not flushed is lost,
what the virtual disk had taken is kept.
"""
import contextlib, os, shutil, subprocess, sys, time

from install_test import Scenario, live, install, answers, MOUNT_PAYLOAD, PASSPHRASE
from vmlib import VM, qcow2, login_screen

DEB = os.environ["NEXUS_DEB"]
NEXT = "99.0"  # the broken "next version"
APPD = "/usr/libexec/nexus-appd"

# Everything of the person, and everything of the system that must come back.
# Written outside the folders that are exchanged.
PICTURES = r"""
mkdir -p /var/lib/nx-test
tree() { # folders... : type, rights, owner, link target, content
  find "$@" -xdev -printf '%y %m %U:%G %p %l\n' | LC_ALL=C sort
  find "$@" -xdev -type f -print0 | LC_ALL=C sort -z | xargs -0 -r sha256sum
}
home() { # and the times, byte for byte the same
  tree /home /usr/local; find /home /usr/local -xdev -printf '%T@ %s %p\n' | LC_ALL=C sort
  getcap -r /home 2>/dev/null
}
system() {
  find /usr -xdev -path /usr/local -prune -o ! -type d -printf '%y %m %U:%G %p %l\n' | LC_ALL=C sort
  find /usr -xdev -path /usr/local -prune -o -type f -print0 | LC_ALL=C sort -z | xargs -0 -r sha256sum
  getcap -r /usr 2>/dev/null | LC_ALL=C sort
}
packages() {
  dpkg-query -W -f='${Package} ${Version} ${db:Status-Status}\n' | LC_ALL=C sort
  dpkg --audit; dpkg --verify | LC_ALL=C sort
}
"""


class Computer:
    def __init__(self, s, encrypt):
        self.s, self.encrypt = s, encrypt
        self.disk = qcow2(s.path("disk.qcow2"), "40G")
        self.vars = s.path("vars.fd")
        self.payload = s.path("payload")
        os.makedirs(self.payload)
        shutil.copy(DEB, os.path.join(self.payload, "nexusos.deb"))
        self.starts = 0

    def switch_on(self):
        self.starts += 1
        return VM(self.s.dir, f"start-{self.starts}", "uefi", [self.disk], vars_file=self.vars,
                  payload=self.payload)

    def up(self, vm=None, key=None, limit=900):
        """Until the system answers. `key`: what to press if the boot menu shows."""
        vm = vm or self.switch_on()
        end, typed = time.monotonic() + limit, time.monotonic()
        while True:
            try:
                while vm.line(time.monotonic() + 3) != "NX_READY":
                    pass
                break
            except TimeoutError:
                if vm.proc.poll() is not None or time.monotonic() > end:
                    vm.shot(f"start-{self.starts}-stuck") if vm.proc.poll() is None else None
                    raise RuntimeError(f"start {self.starts} did not come up; see {vm.serial}")
                if key and "Go back to NexusOS" in vm.log():
                    time.sleep(2)
                    for k in key:
                        vm.key(k)
                    key = None
                elif self.encrypt and time.monotonic() - typed > 30:
                    vm.type(PASSPHRASE + "\n")
                    typed = time.monotonic()
        vm.sh("systemctl is-system-running --wait", 900)
        return vm

    def off(self, vm, how="poweroff"):
        """Restart or power off from inside, and see the machine end."""
        with contextlib.suppress(Exception):
            vm.sh(f"sync; systemctl {how} --no-block", 30)
        try:
            vm.proc.wait(300)
        except subprocess.TimeoutExpired:
            vm.shot(f"start-{self.starts}-no-{how}")
            self.s.check(f"the computer ends on {how}", False, vm.serial)
        finally:
            vm.kill()

    def restart(self, vm, **kw):
        self.off(vm, "reboot")
        return self.up(**kw)


def sh(vm, script, limit=600):
    return vm.sh("set -o pipefail\n" + PICTURES + script, limit, check=True)[1].strip()


def is_(s, vm, what, script, want):
    got = vm.sh(PICTURES + script, 600)[1].strip()
    s.check(what, got == want, "" if got == want else f"{got[-600:]!r}, not {want!r}")


def keep(vm, name):
    sh(vm, f"{name} >/var/lib/nx-test/{name}; test -s /var/lib/nx-test/{name}", 1200)


def same(s, vm, what, name):
    code, out = vm.sh(PICTURES + f"{name} >/tmp/now; diff /var/lib/nx-test/{name} /tmp/now | head -20; "
                      f"cmp -s /var/lib/nx-test/{name} /tmp/now", 1200)
    s.check(what, code == 0, out[-900:])


def installed(c):
    """The released system, with this branch's package on it."""
    s = c.s
    with live(s, "live", "uefi", [c.disk], vars_file=c.vars, payload=c.payload) as vm:
        install(s, vm, answers(encrypt=c.encrypt))
    vm = c.up()
    sh(vm, MOUNT_PAYLOAD)
    s.note("released version " + sh(vm, "dpkg-query -W -f='${Version}' nexusos"))
    # What happens at a start is wanted in the serial log. The kernel's last
    # console gets the messages; with a passphrase to type, that is the screen.
    consoles = "console=ttyS0,115200 console=tty0" if c.encrypt else "console=tty0 console=ttyS0,115200"
    sh(vm, f"""cat >/etc/default/grub.d/zz-restore-test.cfg <<'CFG'
GRUB_CMDLINE_LINUX="$GRUB_CMDLINE_LINUX {consoles} panic=5 systemd.show_status=1 systemd.status_unit_format=description"
GRUB_CMDLINE_LINUX_DEFAULT=""
GRUB_TERMINAL="console serial"
GRUB_SERIAL_COMMAND="serial --unit=0 --speed=115200"
CFG""")
    sh(vm, "DEBIAN_FRONTEND=noninteractive apt-get install -y -o Dpkg::Options::=--force-confold "
           "/run/nxp/nexusos.deb >/var/lib/nx-test/install.log 2>&1 || { tail -30 /var/lib/nx-test/install.log; false; }\n"
           "update-grub >/dev/null 2>&1", 1200)
    is_(s, vm, "this branch's package is in", "test -x /usr/libexec/nexus-restore && echo yes", "yes")
    sh(vm, "useradd -m asha && echo 'Dear diary' >/home/asha/letter && mkdir -p /usr/local/bin && "
           "echo 'built by hand' >/usr/local/bin/mine && head -c 8M /dev/urandom >/home/asha/photo")
    return c.restart(vm)


def bad_update(c, vm):
    """A next version, installed as Settings would: the point is made first."""
    s = c.s
    sh(vm, MOUNT_PAYLOAD)
    sh(vm, f"""rm -rf /var/tmp/nx && mkdir -p /var/tmp/nx && cd /var/tmp/nx
dpkg-deb -R /run/nxp/nexusos.deb d
sed -i 's/^Version: .*/Version: {NEXT}/' d/DEBIAN/control
echo broken >d/usr/share/nexusos/broken-marker
printf '#!/bin/sh\\nexit 1\\n' >d/usr/bin/nexus-calc
echo 'came with the bad version' >d/etc/nexusos-bad.conf
dpkg-deb --root-owner-group -Zzstd -b d bad.deb >/dev/null && rm -rf d""", 1200)
    keep(vm, "system")
    keep(vm, "packages")
    token = sh(vm, f"{APPD} inspect /var/tmp/nx/bad.deb | sed -n 's/.*\"token\":\"\\([^\"]*\\)\".*/\\1/p'")
    sh(vm, f"{APPD} run '{{\"InstallDeb\":\"{token}\"}}' 2>&1 | tail -20", 2400)
    is_(s, vm, "the bad version is installed", "dpkg-query -W -f='${Version}' nexusos", NEXT)
    is_(s, vm, "a restore point was made first", "ls /var/lib/nexus/restore | grep -x 1", "1")
    is_(s, vm, "the boot menu has Go back", "grep -c 'nexus.restore=1' /boot/grub/grub.cfg", "1")
    is_(s, vm, "the next starts are watched", "grub-editenv /boot/grub/grubenv list | grep nexus_trial",
        "nexus_trial=0")
    # What the person does after the update.
    sh(vm, "useradd -m ravi && echo 'after the update' >>/home/asha/letter && echo new >/home/ravi/first")
    keep(vm, "home")


def gone_back(c, vm, what):
    s = c.s
    sh(vm, "for i in $(seq 300); do [ -e /var/lib/nexus/restore/went ] || break; sleep 2; done")
    is_(s, vm, f"{what}: the first start finished", "test ! -e /var/lib/nexus/restore/went && echo yes", "yes")
    same(s, vm, f"{what}: /usr is byte for byte the one from before", "system")
    same(s, vm, f"{what}: dpkg's packages and its check are as before", "packages")
    same(s, vm, f"{what}: /home and /usr/local are byte for byte the same", "home")
    is_(s, vm, f"{what}: the new account is there, the bad version's setting is not",
        "getent passwd ravi >/dev/null && test ! -e /etc/nexusos-bad.conf && echo yes", "yes")
    is_(s, vm, f"{what}: no failed units", "systemctl --failed --no-legend --plain", "")
    s.check(f"{what}: the login screen", vm.wait_screen(login_screen, 120), vm.shot(f"{what.split()[0]}-login"))


def tight_wait(vm, text, limit=900):
    """As wait_serial, but quick enough to cut the power right then."""
    end = time.monotonic() + limit
    while time.monotonic() < end and vm.proc.poll() is None:
        if text in vm.log():
            return True
        time.sleep(0.01)
    return False


def menu(c):
    """A start of a computer whose menu waits with "Go back" chosen."""
    vm = c.switch_on()
    c.s.check("the boot menu shows Go back", vm.wait_serial("Go back to NexusOS", 120), vm.serial)
    time.sleep(3)
    return vm


def plain():
    s = Scenario("restore-plain")
    c = Computer(s, encrypt=False)
    vm = installed(c)
    bad_update(c, vm)

    # It does not start at all: no C library. The point still holds it.
    with contextlib.suppress(Exception):
        vm.sh("sync; rm /usr/lib/x86_64-linux-gnu/libc.so.6; echo s >/proc/sysrq-trigger\n"
              "for ((i = 0; i < 500000; i++)); do :; done; echo b >/proc/sysrq-trigger", 60)
    vm.kill()
    for n in (1, 2):
        vm = c.switch_on()
        s.check(f"bad start {n}", vm.wait_serial("Kernel panic", 600), vm.serial)
        with contextlib.suppress(subprocess.TimeoutExpired):
            vm.proc.wait(60)
        vm.kill()
    vm = menu(c)
    time.sleep(30)
    s.check("the third start waits for the person", "Linux version" not in vm.log(), vm.serial)

    # A power cut while the point is being looked at, while the folders are
    # exchanged, and at the first start afterwards.
    vm.key("ret")
    s.check("cut 1: while looking at the point", tight_wait(vm, "Looking at the restore point: 4"), vm.serial)
    vm.kill()
    vm = menu(c)
    vm.key("ret")
    s.check("cut 2: while exchanging", tight_wait(vm, "Changing the system"), vm.serial)
    vm.kill()
    s.note("cut 2 came " + ("after the end" if "Done. Your files" in vm.log() else "before the end"))
    # The normal entry, the first one: it has to finish what was begun.
    vm = menu(c)
    vm.key("home")
    vm.key("ret")
    s.check("cut 3: at the first start", tight_wait(vm, "Finish going back"), vm.serial)
    time.sleep(1)
    vm.kill()
    vm = c.up(key=["home", "ret"])
    gone_back(c, vm, "menu")

    sh(vm, f"{APPD} restore-go 1 forward", 900)
    vm = c.restart(vm)
    sh(vm, "for i in $(seq 300); do [ -e /var/lib/nexus/restore/went ] || break; sleep 2; done")
    is_(s, vm, "forward: the newer version again",
        "dpkg-query -W -f='${Version}' nexusos; echo; cat /usr/share/nexusos/broken-marker", f"{NEXT}\nbroken")
    same(s, vm, "forward: /home is the same", "home")

    sh(vm, f"{APPD} restore-go 1 back", 900)
    vm = c.restart(vm)
    gone_back(c, vm, "settings")

    newer_kernel(c, vm)
    return s.finish()


def newer_kernel(c, vm):
    """Going back from Settings while the running kernel is one the old system
    does not have. Without its modules /boot/efi would not mount."""
    s = c.s
    sh(vm, f"{APPD} restore-remove 1 && {APPD} restore-make", 2400)
    point = sh(vm, "ls /var/lib/nexus/restore | grep -x '[0-9]*'")
    old = sh(vm, "uname -r")
    keep(vm, "system")
    keep(vm, "packages")
    # Debian's stable kernel: any other than the shipped one will do.
    sh(vm, "for i in $(seq 60); do apt-get update >/dev/null 2>&1 && break; sleep 5; done\n"
           "DEBIAN_FRONTEND=noninteractive apt-get install -y --allow-downgrades linux-image-amd64/trixie "
           ">/var/lib/nx-test/kernel.log 2>&1 || { tail -30 /var/lib/nx-test/kernel.log; false; }", 2400)
    new = sh(vm, f"ls /usr/lib/modules | grep -vx '{old}' | head -1")
    entry = sh(vm, f"""sub=$(grep -o "gnulinux-advanced-[^']*" /boot/grub/grub.cfg | head -1)
one=$(grep -o "gnulinux-{new}-advanced-[^']*" /boot/grub/grub.cfg | head -1)
echo "$sub>$one" """)
    s.note(f"kernels: {old} in the point, {new} added")
    choose = f"grub-editenv /boot/grub/grubenv set 'next_entry={entry}'"
    sh(vm, choose)
    vm = c.restart(vm)
    is_(s, vm, "the added kernel runs", "uname -r", new)
    sh(vm, f"{APPD} restore-go {point} back && {choose}", 900)
    c.off(vm, "reboot")
    # This start exchanges, lends the modules and starts once more by itself.
    vm = c.switch_on()
    try:
        vm.proc.wait(900)
        ended = True
    except subprocess.TimeoutExpired:
        ended = False
        vm.shot("newer-kernel-stuck")
    s.check("newer kernel: the start finishes and restarts by itself", ended, vm.serial)
    vm.kill()
    vm = c.up()
    is_(s, vm, "newer kernel: the old one runs again", "uname -r", old)
    is_(s, vm, "newer kernel: its files left /boot", f"ls /boot | grep -c -- '{new}'", "0")
    # Lent modules go 60 s after the login screen.
    sh(vm, f"for i in $(seq 90); do [ ! -e /usr/lib/modules/{new} ] && break; sleep 2; done")
    gone_back(c, vm, "kernel")
    c.off(vm)


def encrypted():
    s = Scenario("restore-encrypted")
    c = Computer(s, encrypt=True)
    vm = installed(c)
    is_(s, vm, "/boot is a partition of its own", "findmnt -no FSTYPE /boot", "ext4")
    bad_update(c, vm)
    sh(vm, f"{APPD} restore-go 1 back", 900)
    vm = c.restart(vm)
    gone_back(c, vm, "encrypted")
    c.off(vm)
    return s.finish()


if __name__ == "__main__":
    ok = True
    for name in sys.argv[1:] or ["plain", "encrypted"]:
        try:
            ok = {"plain": plain, "encrypted": encrypted}[name]() and ok
        except Exception as e:
            print(f"FAIL restore-{name}: {type(e).__name__}: {e}", flush=True)
            ok = False
    sys.exit(0 if ok else 1)
