"""Login, lock, sleep and the password window in QEMU.

    NEXUS_KEEP=1 tools/iso/test-install.sh uefi   # makes the installed disk
    python3 -B tools/iso/login_test.py [live|installed|sleep]
"""
import os, sys, time

from vmlib import VM, close, login_screen
from install_test import BASE, PASSWORD, USER, Scenario, live, qcow2

ACCENT = (0xF4, 0xC4, 0x30)
WRONG = "not the password"


def secure_prompt(w, h, rgb):
    """The password window: the accent ring of its field and its border."""
    drawn = 0
    for y in range(h // 4, h * 4 // 5):
        for x in range(w // 2 - 230, w // 2 + 230, 2):
            drawn += close(rgb[(y * w + x) * 3:(y * w + x) * 3 + 3], ACCENT)
    return drawn > 250


def same(a, b):
    """The share of sampled pixels two screens have in common."""
    if a[:2] != b[:2]:
        return 0.0
    places = range(0, len(a[2]) - 2, 3 * 97)
    return sum(close(a[2][i:i + 3], b[2][i:i + 3]) for i in places) / len(places)


def running(vm, program):
    return vm.sh(f"pgrep -x {program} >/dev/null")[0] == 0


def until(test, limit=20):
    end = time.monotonic() + limit
    while time.monotonic() < end:
        if test():
            return True
        time.sleep(0.5)
    return False


def live_boot():
    s = Scenario("login-live")
    disk = qcow2(s.path("disk.qcow2"), "8G")
    with live(s, "live", "uefi", [disk], vars_file=s.path("vars.fd")) as vm:
        s.check("the live system signs in by itself", until(lambda: running(vm, "nexus-shell"), 60))
        time.sleep(20)
        s.check("and does not lock by itself", not running(vm, "nexus-lock"), vm.shot("desktop"))
        s.check("the password window program runs", running(vm, "nexus-ask"))
        _, out = vm.sh("journalctl -b -t nexus-comp -t nexus-session --no-pager | grep -iE 'password|lock|error' | tail -20")
        s.note(out.replace("\n", " | "))
        vm.sh("systemctl poweroff")
    return s.finish()


def terminal(s, vm):
    """A terminal inside the user's login session, started as a person would:
    from the shell's search. Only there does polkit find our password window."""
    vm.key("meta_l", "s")
    time.sleep(1.5)
    vm.type("terminal")
    time.sleep(1)
    vm.key("ret")
    s.check("a terminal opens", until(lambda: vm.sh(
        f"for t in $(pgrep -u {USER} -x 'foot|nexus-terminal'); do pgrep -P $t -x zsh >/dev/null && exit 0; done; exit 1")[0] == 0, 30))
    time.sleep(3)


def installed():
    s = Scenario("login-installed")
    base = os.path.join(BASE, "uefi")
    disk = qcow2(s.path("disk.qcow2"), backing=os.path.join(base, "disk.qcow2"))
    with VM(s.dir, "installed", "uefi", [disk], vars_file=os.path.join(base, "vars.fd")) as vm:
        vm.ready()
        vm.sh("systemctl is-system-running --wait", 150)
        _, out = vm.sh("stat -c '%A %U %n' /usr/lib/polkit-1/polkit-agent-helper-1 /usr/bin/pkexec /var/lib/nexus/greeter; "
                       "systemctl cat polkit-agent-helper.socket 2>/dev/null | head -3")
        s.note(out.replace("\n", " | "))
        s.check("the login screen", vm.wait_screen(login_screen, 60), vm.shot("login"))
        vm.type(WRONG + "\n")
        time.sleep(4)
        s.check("login: a wrong password is refused",
                vm.sh(f"pgrep -u {USER} -x nexus-comp")[0] != 0, vm.shot("login-wrong"))
        vm.type("\n")
        time.sleep(1)
        vm.type(PASSWORD + "\n")
        s.check("login: the right password opens the desktop", until(lambda: running(vm, "nexus-shell"), 40))
        time.sleep(3)
        s.check("the password window program runs", running(vm, "nexus-ask"))
        terminal(s, vm)
        desktop = vm.screen()
        vm.shot("desktop")

        # Lock and unlock.
        vm.key("meta_l", "l")
        s.check("Super+L locks", vm.wait_screen(login_screen, 15), vm.shot("locked"))
        vm.type("touch /tmp/leak\n")
        time.sleep(3)
        s.check("lock: a wrong password is refused", running(vm, "nexus-lock"), vm.shot("locked-wrong"))
        s.check("and nothing typed reached the terminal", vm.sh("test ! -e /tmp/leak")[0] == 0)
        vm.sh("pkill -KILL -x nexus-lock")
        time.sleep(0.3)
        s.check("locker killed: the desktop stays covered", same(vm.screen(), desktop) < 0.5,
                vm.shot("locker-killed"))
        s.check("and the locker comes back", until(lambda: running(vm, "nexus-lock"), 15)
                and vm.wait_screen(login_screen, 15))
        time.sleep(1)
        vm.type(PASSWORD + "\n")
        s.check("lock: the right password unlocks", until(lambda: not running(vm, "nexus-lock"), 20))
        time.sleep(2)
        s.check("back to the desktop", same(vm.screen(), desktop) > 0.8, vm.shot("unlocked"))

        # pkexec and the password window.
        vm.type("pkexec /usr/bin/id -u > /tmp/nx-pk; echo $? > /tmp/nx-pk-status\n")
        s.check("pkexec opens the password window", vm.wait_screen(secure_prompt, 20), vm.shot("pkexec"))
        time.sleep(1)
        vm.type(WRONG + "\n")
        time.sleep(5)
        s.check("pkexec: a wrong password is refused",
                vm.sh("test ! -s /tmp/nx-pk && test ! -e /tmp/nx-pk-status")[0] == 0, vm.shot("pkexec-wrong"))
        vm.type(PASSWORD + "\n")
        done = until(lambda: vm.sh("test -e /tmp/nx-pk-status")[0] == 0, 20)
        _, out = vm.sh("cat /tmp/nx-pk-status /tmp/nx-pk")
        s.check("pkexec: the right password runs it as root", done and out.split() == ["0", "0"], out)
        time.sleep(1)
        vm.type("rm /tmp/nx-pk-status; pkexec /usr/bin/id -u; echo $? > /tmp/nx-pk-status\n")
        s.check("asked again", vm.wait_screen(secure_prompt, 20))
        time.sleep(1)
        vm.key("esc")
        done = until(lambda: vm.sh("test -e /tmp/nx-pk-status")[0] == 0, 15)
        _, out = vm.sh("cat /tmp/nx-pk-status")
        s.check("Esc cancels pkexec", done and out.strip() in ("126", "127"), out)
        time.sleep(2)

        _, out = vm.sh(f"journalctl -b --no-pager | grep -c -F -e '{PASSWORD}' -e '{WRONG}'; "
                       "journalctl -b --no-pager -t nexus-comp -t nexus-session | grep -iE 'warn|error|lock|prompt|greeter' | tail -30")
        lines = out.splitlines()
        # The test's own commands are not in the journal; neither is the password.
        s.check("no password in the journal", lines[:1] == ["0"], lines[0] if lines else "")
        s.note(" | ".join(lines[1:]))
        vm.sh("systemctl poweroff")
    return s.finish()


def sleep():
    """Sleep and wake on a graphics card that QEMU can bring back (virtio-gpu
    cannot, nor can the test agent's port): after waking only the screen and
    the keyboard are used."""
    s = Scenario("login-sleep")
    base = os.path.join(BASE, "uefi")
    disk = qcow2(s.path("disk.qcow2"), backing=os.path.join(base, "disk.qcow2"))
    with VM(s.dir, "sleep", "uefi", [disk], vars_file=os.path.join(base, "vars.fd"), gpu="VGA") as vm:
        vm.ready()
        vm.sh("systemctl is-system-running --wait", 150)
        s.check("the login screen", vm.wait_screen(login_screen, 90), vm.shot("login"))
        vm.type(PASSWORD + "\n")
        s.check("signed in", until(lambda: running(vm, "nexus-shell"), 60))
        time.sleep(5)
        terminal(s, vm)
        desktop = vm.screen()
        vm.shot("desktop")
        vm.sh("systemd-run --on-active=1 systemctl suspend")
        asleep = until(lambda: vm.qmp.cmd("query-status")["return"]["status"] == "suspended", 40)
        s.check("it sleeps", asleep)
        if asleep:
            time.sleep(3)
            vm.qmp.cmd("system_wakeup")
            shares = []
            for i in range(40):
                try:
                    shares.append(same(vm.screen(), desktop))
                    if i in (0, 3, 39):
                        vm.shot(f"wake-{i}")
                except (OSError, ValueError, IndexError):
                    pass
                time.sleep(0.25)
            s.check("no picture after waking shows the desktop", shares and max(shares) < 0.5,
                    f"most like the desktop: {max(shares, default=1):.2f} of {len(shares)}")
            vm.key("shift")
            s.check("after waking: the lock screen", vm.wait_screen(login_screen, 30), vm.shot("woke"))
            time.sleep(2)
            vm.type(PASSWORD + "\n")
            s.check("unlock after sleep", vm.wait_screen(lambda *p: same(p, desktop) > 0.8, 30),
                    vm.shot("woke-unlocked"))
    return s.finish()


if __name__ == "__main__":
    which = sys.argv[1:] or ["live", "installed", "sleep"]
    results = [{"live": live_boot, "installed": installed, "sleep": sleep}[name]() for name in which]
    sys.exit(0 if all(results) else 1)
