"""The boot menu page's service in virtual machines: an installed NexusOS 0.1.0
takes the new package, then every choice is proven by which system starts.

  boot_menu_test.py uefi|bios DISK VARS DEB [part...]

DISK is an installed system kept by test-install.sh (NEXUS_KEEP=1): for uefi
the three-windows scenario (NexusOS, a pretend Windows, a pretend Pop!_OS),
for bios the bios scenario. It is never written; the work is on an overlay in
NEXUS_VM_DIR. Only image files are ever given to QEMU.
"""
import json, os, re, shutil, sys, time

import install_test as it
from vmlib import VM, qcow2, login_screen, close as it_close

ACCENT = (0xF4, 0xC4, 0x30)

CALL = "busctl --timeout=300 --json=short call org.nexusos.Boot1 /org/nexusos/Boot1 org.nexusos.Boot1"


class Machine:
    def __init__(self, s, firmware, disk, vars_file):
        self.s, self.firmware, self.disk, self.vars, self.n = s, firmware, disk, vars_file, 0
        self.payload = s.path("payload")

    def vm(self, name):
        self.n += 1
        return VM(self.s.dir, f"{self.n:02}-{name}", self.firmware, [self.disk],
                  vars_file=self.vars, payload=self.payload)

    def starts(self, label, keys=(), shot_after=None, limit=150, expect=None):
        """Starts the machine and says which system came up, and after how long.
        `keys` are pressed in GRUB, `shot_after` seconds after it is up."""
        with self.vm(label) as vm:
            began, menu_at, done = time.monotonic(), None, False
            end = began + limit
            while time.monotonic() < end and vm.proc.poll() is None:
                log = vm.log()
                if menu_at is None:
                    if self.firmware == "bios":
                        menu_at = began + 2 if time.monotonic() > began + 2 else None
                    elif re.search(r'starting Boot\w+ "NexusOS"', log):
                        menu_at = time.monotonic()
                if menu_at and not done and time.monotonic() - menu_at >= (shot_after or 2.5):
                    vm.shot(f"{label}-menu")
                    for k in keys:
                        vm.key(k)
                        time.sleep(0.2)
                    done = True
                what = next((n for m, n in (("FAKE_WINDOWS_BOOTED", "windows"), ("FAKE_POP_BOOTED", "pop"),
                                            ("FAKE_OTHER_BOOTED", "other")) if m in log), None)
                if what is None:
                    try:
                        if vm.line(time.monotonic() + 0.3) == "NX_READY":
                            what = "nexus"
                    except TimeoutError:
                        pass
                else:
                    time.sleep(0.3)
                if what:
                    took = time.monotonic() - (menu_at or began)
                    self.s.note(f"{label}: {what} came up after {took:.0f} s")
                    if expect:
                        self.s.check(f"{label}: {expect} starts", what == expect, f"{what} did")
                    return what, took
            vm.shot(f"{label}-nothing")
            self.s.check(f"{label}: something starts", False, "nothing did")
            return None, limit

    def work(self, label, job, keys=()):
        """Runs `job(vm)` in NexusOS and shuts it down. `keys` pick NexusOS in
        the menu where something else is the default."""
        with self.vm(label) as vm:
            if keys:
                if self.firmware == "bios":
                    time.sleep(4.5)
                else:
                    vm.wait_serial('"NexusOS"', 60)
                    time.sleep(2.5)
                for k in keys:
                    vm.key(k)
                    time.sleep(0.2)
            try:
                vm.ready(200)
            except TimeoutError:
                self.s.check(f"{label}: NexusOS comes up", False, "it did not")
                return None
            vm.sh("systemctl is-system-running --wait; udevadm settle", 150)
            out = job(vm)
            vm.sh("sync; systemctl poweroff")
            try:
                vm.proc.wait(60)
            except Exception:
                self.s.note(f"{label}: did not power off")
        return out


def call(vm, method, *args, ok=True, user=None):
    words = " ".join(f"'{a}'" for a in args)
    who = f"runuser -u {user} -- " if user else ""
    sig = "s" if args else ""
    return vm.sh(f"{who}{CALL} {method} {sig} {words} 2>&1", 320, check=ok)


def state(vm):
    _, out = call(vm, "State")
    return json.loads(json.loads(out.splitlines()[-1])["data"][0])


def apply(vm, s, choices, ok=True, what="Apply"):
    status, out = call(vm, "Apply", json.dumps(choices), ok=False)
    s.check(f"{what} is {'done' if ok else 'refused'}", (status == 0) == ok, out[-200:])
    return out


def sha(vm, path="/boot/grub/grub.cfg"):
    return vm.sh(f"sha256sum {path} | cut -c1-64", check=True)[1].strip()


def titles(vm):
    return vm.sh("grep -E \"^ *menuentry|^submenu\" /boot/grub/grub.cfg | grep -v '^\\s' | cut -d\"'\" -f2", check=True)[1].splitlines()


def key_of(st, kind, word=""):
    return next(e["key"] for e in st["entries"] if e["kind"] == kind and word in e["title"])


def update_package(vm, s):
    """From 0.1.0 to the package, the way an installed system gets it."""
    vm.sh(it.MOUNT_PAYLOAD.split("\n[ -e")[0], check=True)
    _, before = vm.sh("cat /boot/grub/grub.cfg")
    status, out = vm.sh("DEBIAN_FRONTEND=noninteractive dpkg -i /run/nxp/nexusos.deb 2>&1", 900)
    s.check("the package updates the installed 0.1.0", status == 0, out[-500:])
    s.check("no update-grub trouble", "standard boot menu is made instead" not in out)
    code, _ = vm.sh("dpkg-divert --list /usr/sbin/grub-mkconfig | grep -q debian && test -x /usr/sbin/grub-mkconfig.debian "
                    "&& head -3 /usr/sbin/grub-mkconfig | grep -q Debian && test ! -e /etc/nexus/boot.json")
    s.check("grub-mkconfig goes through ours, and no choices are made yet", code == 0)
    _, after = vm.sh("cat /boot/grub/grub.cfg")
    names = lambda t: re.findall(r"^\s*menuentry '([^']+)'", t, re.M)
    s.check("the menu names what it named before", names(before) == names(after),
            f"{names(before)} -> {names(after)}")
    vm.sh("systemctl daemon-reload; systemctl reload dbus", check=True)


def menu_drawn(vm):
    """Whether GRUB's list is on the screen: a chosen line in the accent
    colour, under the mark, where the still picture has nothing. BIOS draws
    at 640x480 with the list near the left edge, so the whole width counts."""
    w, h, rgb = vm.screen()
    return sum(it_close(rgb[(y * w + x) * 3:(y * w + x) * 3 + 3], ACCENT)
               for y in range(h * 55 // 100, h * 90 // 100) for x in range(w)) > 40


# ---- UEFI, three systems ----

def uefi(s, m, parts):
    def first(vm):
        update_package(vm, s)
        st = state(vm)
        kinds = [e["kind"] for e in st["entries"]]
        s.note("entries: " + " | ".join(f"{e['title']} [{e['key']}]" for e in st["entries"]))
        s.check("the present menu is the first state", not st["applied"] and kinds[0] == "nexus"
                and {"windows", "linux", "firmware"} <= set(kinds), str(kinds))
        s.check("GRUB can write here, UEFI", st["writes"] and st["uefi"], str(st))
        s.note(f"firmware starts first: {st['first']}; waiting time read: {st['choices']['timeout']}")
        return st

    st = m.work("update", first)
    nexus, windows, pop = key_of(st, "nexus"), key_of(st, "windows"), key_of(st, "linux", "Pop")
    firmware = key_of(st, "firmware")
    base = st["choices"]
    m.starts("untouched", expect="nexus")

    def chosen(**changes):
        return {**base, "order": [windows, nexus, pop, firmware], **changes}

    # Order, name, default, time.
    def order(vm):
        apply(vm, s, chosen(default=windows, timeout=12, names={windows: "Windows 11"}))
        t = titles(vm)
        s.note("menu: " + " | ".join(t))
        s.check("order and name are in the menu", t[0] == "Windows 11" and t[1].startswith("NexusOS"), str(t))
        s.check("the old menu is kept beside", vm.sh("test -s /boot/grub/grub.cfg.before")[0] == 0)
        s.check("nothing left behind", vm.sh("ls /boot/grub/ | grep -E 'nexus-(new|std)|nexus-tmp'")[0] != 0)

    m.work("order", order)
    _, took = m.starts("default-windows", expect="windows")
    s.check("it waited the chosen time", 11 <= took <= 25, f"{took:.0f} s for 12")
    # NexusOS is second in the menu and still the default when chosen.
    m.work("default-nexus", lambda vm: apply(vm, s, chosen(default="", timeout=4)), keys=("down", "ret"))
    m.starts("default-nexus-second", expect="nexus", shot_after=1.5)
    m.starts("second-line-by-hand", keys=("up", "ret"), shot_after=1.5, expect="windows")

    # Hide, show, and what cannot be hidden.
    def hide(vm):
        apply(vm, s, chosen(hidden=[pop], timeout=4))
        s.check("the hidden system is left out", not any("Pop" in t for t in titles(vm)), str(titles(vm)))
        s.check("and still listed to be shown again", any(e["key"] == pop for e in state(vm)["entries"]))
        before = sha(vm)
        apply(vm, s, chosen(hidden=[nexus]), ok=False, what="hiding NexusOS")
        apply(vm, s, chosen(timeout=99), ok=False, what="99 seconds")
        apply(vm, s, chosen(words="init=/bin/sh"), ok=False, what="init= as a kernel word")
        apply(vm, s, chosen(names={windows: "a'; reboot"}), ok=False, what="a quote in a name")
        s.check("refusals change nothing", sha(vm) == before)
        for method, arg in (("RestartInto", "no-such"), ("RestartInto", "x; reboot")):
            code, out = call(vm, method, arg, ok=False)
            s.check(f"{method} {arg!r} is refused", code != 0, out[-150:])
        for method, args in (("State", ()), ("Apply", (json.dumps(chosen()),)), ("Restore", ()),
                             ("PutFirst", ()), ("Scan", ()), ("RestartInto", (windows,))):
            code, out = call(vm, method, *args, ok=False, user=it.USER)
            s.check(f"{method} without a session at the screen is refused", code != 0 and
                    ("polkit" in out or "Access" in out or "only for" in out), out[-150:])
        s.check("still nothing changed", sha(vm) == before)

    m.work("hide", hide)

    # Restart into, once.
    def once(vm):
        apply(vm, s, chosen(timeout=20))
        code, out = call(vm, "RestartInto", windows, ok=False)
        s.check("restart into Windows is taken", code == 0, out[-200:])

    m.work("restart-into", once)
    _, took = m.starts("once", expect="windows")
    s.check("restart into does not wait out the menu", took < 15, f"{took:.0f} s")
    m.starts("after-once", expect="nexus")

    # A new kernel afterwards, installed the way Debian's packages do it.
    def kernel(vm):
        apply(vm, s, chosen(timeout=4, names={windows: "Windows 11"}, hidden=[pop]))
        _, out = vm.sh("""set -e
old=$(uname -r); new=99.0.0-nexustest-amd64
cp /boot/vmlinuz-$old /boot/vmlinuz-$new; cp /boot/config-$old /boot/config-$new; cp -a /lib/modules/$old /lib/modules/$new
run-parts --arg=$new --arg=/boot/vmlinuz-$new /etc/kernel/postinst.d 2>&1 | tail -5
# The kernel under the new name is still the old one and looks for its old
# modules: give it the start-up file that has them, or it cannot start at all.
cp /boot/initrd.img-$old /boot/initrd.img-$new
ls /boot""", 600, check=True)
        t = titles(vm)
        s.check("after a new kernel the order, name and hidden stay",
                t[0] == "Windows 11" and not any("Pop" in x for x in t), str(t))
        s.check("the new kernel is the NexusOS entry's",
                vm.sh("grep -m1 '^\\s*linux' /boot/grub/grub.cfg | grep -q 99.0.0-nexustest")[0] == 0)

    m.work("kernel", kernel)
    m.starts("new-kernel", expect="nexus", shot_after=1.5)

    def which(vm):
        s.check("and it is the one running", "99.0.0-nexustest" in vm.sh("cat /proc/cmdline")[1])
        vm.sh("rm -rf /boot/vmlinuz-99.0.0* /boot/initrd.img-99.0.0* /boot/config-99.0.0* /lib/modules/99.0.0-nexustest; update-grub 2>&1", 600, check=True)

    m.work("new-kernel-running", which)

    # A system removed, found gone, and found again.
    def removed(vm):
        vm.sh("mv /boot/efi/EFI/Microsoft/Boot/bootmgfw.efi /root/bootmgfw.kept; sync", check=True)
        code, out = call(vm, "Scan", ok=False)
        found = json.loads(json.loads(out.splitlines()[-1])["data"][0]) if code == 0 else []
        s.note(f"scan: {found}")
        s.check("the scan says Windows is gone", any(f["key"] == windows and f["status"] == "gone" for f in found), out[-200:])
        apply(vm, s, chosen(timeout=4, names={windows: "Windows 11"}, default=windows))
        t = titles(vm)
        s.check("Apply takes it out of the menu", "Windows 11" not in t, str(t))

    m.work("removed", removed)
    m.starts("without-windows", expect="nexus", shot_after=1.5)

    def back(vm):
        vm.sh("cp /root/bootmgfw.kept /boot/efi/EFI/Microsoft/Boot/bootmgfw.efi; sync", check=True)
        code, out = call(vm, "Scan", ok=False)
        found = json.loads(json.loads(out.splitlines()[-1])["data"][0]) if code == 0 else []
        s.check("the scan finds Windows as new", any(f["key"] == windows and f["status"] == "new" for f in found), out[-200:])
        apply(vm, s, chosen(timeout=4, names={windows: "Windows 11"}, default=windows))
        s.check("it is back with its name, first", titles(vm)[0] == "Windows 11", str(titles(vm)))

    m.work("back", back)
    m.starts("windows-back", expect="windows")

    # Off: at once, and Esc still opens the menu.
    m.work("off", lambda vm: apply(vm, s, chosen(timeout=0)), keys=("down", "ret"))
    _, took = m.starts("off", expect="nexus", shot_after=30)
    hidden_menu(s, m)

    # The one used last.
    m.work("last", lambda vm: apply(vm, s, chosen(default="last", timeout=6)))
    m.starts("choose-pop", keys=("down", "down", "ret"), expect="pop")
    m.starts("pop-again", expect="pop")
    m.starts("choose-windows", keys=("up", "up", "up", "ret"), expect="windows")
    m.starts("windows-again", expect="windows")

    # Looks, safe graphics, extra words, the undo entry.
    def looks(vm):
        vm.sh("touch /boot/nexus-undo-available", check=True)
        apply(vm, s, chosen(timeout=30, large=True, safe=True, words="nexus.test=1"))
        t = titles(vm)
        s.check("safe graphics and undo are in the menu", "NexusOS (safe graphics)" in t
                and vm.sh("grep -q 'Undo the last update' /boot/grub/grub.cfg")[0] == 0, str(t))
        s.check("the large font is made", vm.sh("test -s /boot/grub/themes/nexus/large.pf2 && grep -q NexusLarge /boot/grub/themes/nexus/menu-large.txt")[0] == 0)

    m.work("looks", looks, keys=("down", "ret"))
    m.starts("large", keys=("up", "ret"), shot_after=4)

    def words(vm):
        _, line = vm.sh("cat /proc/cmdline")
        s.check("the extra word reached the kernel", "nexus.test=1" in line, line)
        apply(vm, s, chosen(timeout=30, look="plain"))
        vm.sh("rm /boot/nexus-undo-available")

    m.work("words", words)
    m.starts("plain", keys=("ret",), shot_after=4)

    # Power cut in the middle of Apply, at several moments.
    m.work("before-cuts", lambda vm: apply(vm, s, chosen(default="", timeout=4)))
    for i, delay in enumerate((0.2, 1.0, 2.0, 3.5, 6.0)):
        with m.vm(f"cut-{i}") as vm:
            vm.ready(200)
            vm.sh("systemctl is-system-running --wait", 150)
            new = json.dumps(chosen(default="", timeout=4, names={windows: f"Cut {i}"}))
            vm.sh(f"(sleep 0.1; {CALL} Apply s '{new}' >/root/cut.log 2>&1) >/dev/null 2>&1 &", check=True)
            time.sleep(delay)
        s.note(f"power cut {delay} s into Apply")
        m.starts(f"after-cut-{i}", expect="nexus", shot_after=1.5)

        def whole(vm, i=i):
            code, out = vm.sh("grub-script-check /boot/grub/grub.cfg && grep -c ^menuentry /boot/grub/grub.cfg")
            s.check(f"cut {i}: the menu is whole", code == 0, out)
            st = state(vm)
            s.check(f"cut {i}: the choices can be read", not st["unreadable"], str(st["choices"]))
            s.note(f"cut {i}: Windows is called {titles(vm)[0]!r}")

        m.work(f"whole-{i}", whole)

    # Unreadable choices.
    def unreadable(vm):
        vm.sh("echo '{\"version\":1,' > /etc/nexus/boot.json", check=True)
        _, out = vm.sh("update-grub 2>&1", 600, check=True)
        s.check("update-grub makes the standard menu", "standard boot menu is made instead" in out
                and titles(vm)[0].startswith("NexusOS"), out[-300:])
        s.check("the page is told", state(vm)["unreadable"])

    m.work("unreadable", unreadable)
    m.starts("after-unreadable", expect="nexus", shot_after=0.5)

    # A full /boot.
    def full(vm):
        apply(vm, s, chosen(default="", timeout=4))
        before = sha(vm)
        vm.sh("dd if=/dev/zero of=/boot/fill bs=1M 2>/dev/null; dd if=/dev/zero of=/boot/fill2 bs=1k 2>/dev/null; sync; df /boot | tail -1", 900)
        apply(vm, s, chosen(default=windows, timeout=9), ok=False, what="Apply on a full disk")
        s.check("the menu is as before", sha(vm) == before)
        _, out = vm.sh("update-grub 2>&1", 600)
        s.check("update-grub on a full disk leaves a whole menu",
                vm.sh("grub-script-check /boot/grub/grub.cfg && grep -q '^menuentry' /boot/grub/grub.cfg")[0] == 0, out[-300:])
        vm.sh("rm -f /boot/fill /boot/fill2; sync")

    m.work("full", full)
    m.starts("after-full", expect="nexus", shot_after=1.5)

    # The firmware's order: Windows took the place.
    def put_first(vm):
        _, out = vm.sh("efibootmgr", check=True)
        labels, order = it.entries(out)
        win = next(k for k, v in labels.items() if v == "Windows Boot Manager")
        vm.sh(f"efibootmgr -q -o {','.join([win] + [o for o in order if o != win])}", check=True)
        st = state(vm)
        s.check("the page sees Windows first", st["first"] == "Windows Boot Manager" and not st["nexus_first"], str(st["first"]))
        code, out = call(vm, "PutFirst", ok=False)
        _, after = vm.sh("efibootmgr")
        new_labels, new = it.entries(after)
        s.check("Put NexusOS first moves one and deletes none", code == 0 and new_labels == labels
                and new_labels[new[0]] == "NexusOS" and sorted(new) == sorted(order), f"{out[-150:]} {new}")

    m.work("put-first", put_first)

    # Restore.
    def restore(vm):
        code, out = call(vm, "Restore", ok=False)
        s.check("Restore is done", code == 0, out[-200:])
        s.check("no choices, the standard menu", vm.sh("test ! -e /etc/nexus/boot.json")[0] == 0
                and titles(vm)[0].startswith("NexusOS"), str(titles(vm)))

    m.work("restore", restore)
    m.starts("after-restore", expect="nexus", shot_after=0.5)


def hidden_menu(s, m):
    """With the waiting time off the menu can still be opened: one press of
    Esc (a second would leave the menu for GRUB's command line), and on BIOS
    Shift too. UEFI firmware does not tell GRUB of Shift."""
    def esc(vm):
        # GRUB listens for about a second and a half once it has started.
        time.sleep(3.0 if m.firmware == "bios" else 0.8)
        vm.key("esc")

    def shift(vm):
        for _ in range(20):
            vm.qmp.cmd("send-key", keys=[{"type": "qcode", "data": "shift"}], **{"hold-time": 300})
            time.sleep(0.35)

    ways = [("off-esc", "one press of Esc", esc)]
    if m.firmware == "bios":
        ways.append(("off-shift", "Shift", shift))
    for label, what, press in ways:
        with m.vm(label) as vm:
            if m.firmware == "uefi":
                vm.wait_serial('"NexusOS"', 40)
            press(vm)
            time.sleep(8)
            s.check(f"with the time off, {what} opens the menu and it stays", menu_drawn(vm),
                    vm.shot(f"{label}-menu"))


def looks(s, m, parts):
    """Large text and the hidden menu only, on a fresh update."""
    def first(vm):
        update_package(vm, s)
        return state(vm)

    st = m.work("update", first)
    windows = key_of(st, "windows")
    base = st["choices"]
    m.work("large", lambda vm: apply(vm, s, {**base, "timeout": 30, "large": True, "safe": True,
                                             "names": {windows: "Windows 11"}}))
    m.starts("large", keys=("ret",), shot_after=4, expect="nexus")
    m.work("off", lambda vm: apply(vm, s, {**base, "timeout": 0}))
    hidden_menu(s, m)


def page(s, m):
    """The page itself, at the screen, with the password window."""
    with m.vm("page") as vm:
        vm.ready(200)
        vm.sh("systemctl is-system-running --wait", 150)
        s.check("the login screen", vm.wait_screen(login_screen, 60), vm.shot("page-login"))
        vm.type(it.PASSWORD + "\n")
        code, out = vm.sh(f"""
for i in $(seq 30); do
  uid=$(id -u {it.USER}); sock=$(ls /run/user/$uid/wayland-* 2>/dev/null | grep -v lock | head -1)
  [ -n "$sock" ] && pgrep -u {it.USER} -x nexus-shell >/dev/null && break
  sleep 1
done
sleep 4
runuser -u {it.USER} -- env HOME=/home/{it.USER} XDG_RUNTIME_DIR=/run/user/$uid WAYLAND_DISPLAY=${{sock##*/}} \
  DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$uid/bus setsid nexus-settings --page boot >/tmp/settings.log 2>&1 &
sleep 6; pgrep -u {it.USER} -f nexus-settings""", 120)
        s.check("Settings opens on the page", code == 0, out[-200:])
        vm.shot("page-open")
        vm.key("tab")
        time.sleep(0.5)
        vm.key("alt", "down")
        time.sleep(1)
        vm.shot("page-moved")
        # Apply: the row at the top, its second button.
        vm.key("up")
        time.sleep(0.3)
        vm.key("right")
        time.sleep(0.3)
        vm.key("ret")
        time.sleep(3)
        vm.shot("page-password")
        s.check("nothing is written before the password", vm.sh("test ! -e /etc/nexus/boot.json")[0] == 0)
        vm.type(it.PASSWORD + "\n")
        code = 1
        for _ in range(60):
            code, _ = vm.sh("test -s /etc/nexus/boot.json")
            if code == 0:
                break
            time.sleep(2)
        time.sleep(3)
        vm.shot("page-applied")
        _, out = vm.sh("cat /etc/nexus/boot.json; journalctl -b -u nexus-boot --no-pager | tail -5")
        s.check("Apply on the page, with the password, writes the choices", code == 0, out[-400:])
        vm.sh("sync; systemctl poweroff")
        vm.proc.wait(60)
    m.starts("after-page", expect="nexus", shot_after=1.5)


# ---- BIOS ----

OTHER = """cat >>/etc/grub.d/40_custom <<'NX_ENTRY'
menuentry 'Test system' {
	insmod serial
	serial --unit=0 --speed=115200
	terminal_output serial
	echo FAKE_OTHER_BOOTED
	sleep 600
}
NX_ENTRY
update-grub 2>&1"""


def bios(s, m, parts):
    def first(vm):
        update_package(vm, s)
        vm.sh(OTHER, 600, check=True)
        st = state(vm)
        s.note("entries: " + " | ".join(f"{e['title']} [{e['key']}]" for e in st["entries"]))
        s.check("BIOS: GRUB can write, no UEFI", st["writes"] and not st["uefi"])
        s.check("the own entry is listed", any(e["title"] == "Test system" for e in st["entries"]))
        return st

    st = m.work("update", first)
    nexus = key_of(st, "nexus")
    other = next(e["key"] for e in st["entries"] if e["title"] == "Test system")
    base = st["choices"]
    m.starts("untouched", expect="nexus")
    m.work("order", lambda vm: apply(vm, s, {**base, "order": [other, nexus], "default": other, "timeout": 8,
                                             "names": {other: "Marker"}}))
    m.starts("default-other", expect="other")
    m.work("nexus", lambda vm: apply(vm, s, {**base, "order": [other, nexus], "timeout": 5}), keys=("down", "ret"))
    m.starts("default-nexus", expect="nexus", shot_after=1)

    def once(vm):
        code, out = call(vm, "RestartInto", other, ok=False)
        s.check("restart into is taken", code == 0, out[-200:])
        code, out = call(vm, "PutFirst", ok=False)
        s.check("no firmware order on BIOS", code != 0, out[-150:])

    m.work("once", once)
    m.starts("once", expect="other")
    m.starts("after-once", expect="nexus")

    def restore(vm):
        code, out = call(vm, "Restore", ok=False)
        s.check("Restore is done", code == 0 and titles(vm)[0].startswith("NexusOS"), out[-200:])

    m.work("off", lambda vm: apply(vm, s, {**base, "timeout": 0}))
    hidden_menu(s, m)
    m.work("restore", restore)
    m.starts("after-restore", expect="nexus")


def main():
    firmware, disk, vars_file, deb = sys.argv[1:5]
    parts = sys.argv[5:] or ["all"]
    s = it.Scenario(f"boot-menu-{firmware}" + ("" if parts == ["all"] else "-" + "-".join(parts)))
    overlay = qcow2(s.path("disk.qcow2"), backing=os.path.abspath(disk))
    own_vars = s.path("vars.fd")
    if firmware == "uefi":
        shutil.copy(vars_file, own_vars)
    os.makedirs(s.path("payload"))
    shutil.copy(deb, s.path("payload/nexusos.deb"))
    m = Machine(s, firmware, overlay, own_vars)
    if parts == ["page"]:
        def setup(vm):
            update_package(vm, s)
        m.work("update", setup)
        page(s, m)
    elif parts == ["looks"]:
        looks(s, m, parts)
    else:
        (uefi if firmware == "uefi" else bios)(s, m, parts)
    sys.exit(0 if s.finish() else 1)


if __name__ == "__main__":
    main()
