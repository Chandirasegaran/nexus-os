"""Login, lock, sleep and the password window in QEMU.

    NEXUS_KEEP=1 tools/iso/test-install.sh uefi   # makes the installed disk
    python3 -B tools/iso/login_test.py [live|installed|accounts|monitors|pin|sleep|soak|extras|remote]
"""
import base64, json, os, subprocess, sys, time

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


def lock_screen(w, h, rgb):
    """The lock's cover with its large white clock, or its password step."""
    white = 0
    for y in range(h * 14 // 100, h * 30 // 100, 2):
        for x in range(w // 2 - 150, w // 2 + 150, 2):
            white += min(rgb[(y * w + x) * 3:(y * w + x) * 3 + 3]) > 242
    return white > 600 or login_screen(w, h, rgb)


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
    # The shell in it runs before the window is there to take keys.
    since = time.monotonic()
    s.check("its window is there", until(lambda: "erminal" in nexus(vm, "windows"), 30))
    s.note(f"window {time.monotonic() - since:.1f} s after its shell")
    time.sleep(2)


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
        # The right one typed while a wrong one is still checked arrives whole.
        for pause in (0.3, 2):
            vm.type(WRONG + "\n")
            time.sleep(pause)
            vm.type(PASSWORD + "\n")
            s.check(f"login: the right password, typed {pause} s after a wrong one, opens the desktop",
                    until(lambda: running(vm, "nexus-shell"), 40))
            time.sleep(3)
            vm.sh(f"loginctl terminate-user {USER}")
            time.sleep(2)
            s.check("the login screen is back after the session", vm.wait_screen(login_screen, 20),
                    vm.shot("signed-out"))
            time.sleep(1.5)
        vm.type(PASSWORD + "\n")
        s.check("login: the right password opens the desktop", until(lambda: running(vm, "nexus-shell"), 40))
        time.sleep(3)
        s.check("the password window program runs", running(vm, "nexus-ask"))
        s.check("the session has a PATH", vm.sh("tr '\\0' '\\n' </proc/$(pgrep -o -x nexus-shell)/environ | grep -q '^PATH=/usr'")[0] == 0)
        s.check("the home folder has its usual folders", vm.sh(
            f"cd /home/{USER} && ls -d Desktop Documents Downloads Music Pictures Videos")[0] == 0)
        conf = f"/home/{USER}/.config/nexus/settings.toml"
        as_user(vm, f"mkdir -p {os.path.dirname(conf)}; [ -e {conf} ] && cp {conf} /tmp/kept.toml; "
                    f"printf '[appearance]\\naccent = \"#FF9478\"\\n' > {conf}.new && mv {conf}.new {conf}")
        s.check("the start screen follows the accent", until(
            lambda: vm.sh("grep -q 'accent=#FF9478' /var/lib/nexus/splash.conf")[0] == 0, 10), vm.sh("cat /var/lib/nexus/splash.conf")[1])
        as_user(vm, f"if [ -e /tmp/kept.toml ]; then mv /tmp/kept.toml {conf}; else printf '' > {conf}; fi")
        s.check("and back", until(lambda: vm.sh("grep -q 'accent=#F4C430' /var/lib/nexus/splash.conf")[0] == 0, 10))
        terminal(s, vm)
        desktop = steady(vm)
        vm.shot("desktop")

        # Lock and unlock.
        vm.key("meta_l", "l")
        s.check("Super+L locks", vm.wait_screen(lock_screen, 15), vm.shot("locked"))
        vm.type("touch /tmp/leak\n")
        time.sleep(3)
        s.check("lock: a wrong password is refused", running(vm, "nexus-lock"), vm.shot("locked-wrong"))
        s.check("and nothing typed reached the terminal", vm.sh("test ! -e /tmp/leak")[0] == 0)
        vm.sh("pkill -KILL -x nexus-lock")
        time.sleep(0.3)
        s.check("locker killed: the desktop stays covered", same(vm.screen(), desktop) < 0.5,
                vm.shot("locker-killed"))
        s.check("and the locker comes back", until(lambda: running(vm, "nexus-lock"), 15)
                and vm.wait_screen(lock_screen, 15))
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


def steady(vm, limit=20):
    """The screen once nothing moves on it any more."""
    last = [vm.screen()]

    def still():
        time.sleep(1)
        last.append(vm.screen())
        return same(last[-1], last[-2]) > 0.995
    until(still, limit)
    return last[-1]


def session(vm):
    return vm.sh(f"pgrep -u {USER} -x nexus-shell >/dev/null")[0] == 0


def at_login(s, vm):
    """Sign out, and a fresh login screen."""
    vm.sh(f"loginctl terminate-user {USER}; systemctl stop greetd; sleep 2; pkill -u {USER}; systemctl start greetd", 60)
    ok = vm.wait_screen(login_screen, 60)
    time.sleep(2)
    return ok


def sign_in(s, vm, keys, label, want=True, wait=40):
    s.check(f"{label}: at the login screen", at_login(s, vm))
    for key in keys:
        vm.type(key)
    vm.type("\n")
    if want:
        s.check(label, until(lambda: session(vm), wait), vm.shot(label.split(":")[0].replace(" ", "-")))
    else:
        time.sleep(8)
        s.check(label, not session(vm), vm.shot(label.split(":")[0].replace(" ", "-")))


def set_password(vm, password):
    # Through a file of base64: the text may be long or not Latin.
    line = base64.b64encode(f"{USER}:{password}\n".encode()).decode()
    vm.sh(f"echo {line} | base64 -d | chpasswd", check=True)


def keyboard(vm, layout, variant=""):
    vm.sh(f"sed -i -e 's/^XKBLAYOUT=.*/XKBLAYOUT=\"{layout}\"/' -e 's/^XKBVARIANT=.*/XKBVARIANT=\"{variant}\"/' /etc/default/keyboard", check=True)


def as_user(vm, script):
    """Runs a script with the user's session bus."""
    line = base64.b64encode(script.encode()).decode()
    return vm.sh(f"echo {line} | base64 -d | runuser -u {USER} -- env XDG_RUNTIME_DIR=/run/user/$(id -u {USER}) "
                 f"DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u {USER})/bus sh 2>&1")[1]


def nexus(vm, request):
    """Asks the window manager of the user's session."""
    return as_user(vm, "NEXUS_SOCKET=$(ls $XDG_RUNTIME_DIR/nexus-wayland-*.sock | head -1) nexus-msg '" + request + "'")


def installed_vm(s, **options):
    base = os.path.join(BASE, "uefi")
    disk = qcow2(s.path("disk.qcow2"), backing=os.path.join(base, "disk.qcow2"))
    return VM(s.dir, "installed", "uefi", [disk], vars_file=os.path.join(base, "vars.fd"), **options)


def accounts():
    """Layouts, the longest password, locked and expired accounts."""
    s = Scenario("login-accounts")
    with installed_vm(s) as vm:
        vm.ready()
        vm.sh("systemctl is-system-running --wait", 150)
        vm.sh("cp /etc/default/keyboard /root/keyboard.was")
        # InScript Tamil: the keys k and l give two Tamil letters.
        set_password(vm, "\u0b95\u0ba4" * 4)
        keyboard(vm, "in", "tam")
        sign_in(s, vm, "kl" * 4, "Tamil layout: a Tamil password signs in")
        keyboard(vm, "fr")
        set_password(vm, "aaaazzzz")
        sign_in(s, vm, "qqqqwwww", "French layout: the keys as printed there")
        vm.sh("cp /root/keyboard.was /etc/default/keyboard")
        set_password(vm, "n" * 511)
        sign_in(s, vm, "n" * 511, "511 bytes: a password of that length signs in", wait=60)
        set_password(vm, PASSWORD)
        vm.sh(f"passwd -l {USER}")
        sign_in(s, vm, PASSWORD, "locked: the right password is refused", want=False)
        vm.sh(f"passwd -u {USER}; chage -E 0 {USER}")
        sign_in(s, vm, PASSWORD, "expired: the right password is refused", want=False)
        vm.sh(f"chage -E -1 {USER}")
        sign_in(s, vm, PASSWORD, "and back: it signs in")
        vm.sh("systemctl poweroff")
    return s.finish()


def monitors():
    """A second monitor plugged in and pulled while the screen is locked."""
    s = Scenario("login-monitors")
    with installed_vm(s, gpu="virtio-vga,max_outputs=2") as vm:
        vm.ready()
        vm.sh("systemctl is-system-running --wait", 150)
        sign_in(s, vm, PASSWORD, "signs in")
        time.sleep(5)
        connector = "/sys/class/drm/card*-Virtual-2/status"
        lit = f"cat {connector}"
        vm.key("meta_l", "l")
        s.check("locks", vm.wait_screen(lock_screen, 15))
        vm.sh(f"echo on > $(ls {connector}); udevadm trigger --action=change --subsystem-match=drm")
        time.sleep(5)
        _, out = vm.sh(f"{lit}; journalctl -b --no-pager -t nexus-session -t nexus-comp | grep -iE 'screen|output|monitor' | tail -5")
        s.check("the second monitor is there", out.startswith("connected"), out)
        s.note(out.replace("\n", " | "))
        s.check("still locked with two", running(vm, "nexus-lock"), vm.shot("plugged"))
        vm.sh(f"echo off > $(ls {connector}); udevadm trigger --action=change --subsystem-match=drm")
        time.sleep(5)
        s.check("pulled again: the lock screen stays", vm.wait_screen(lock_screen, 10)
                and running(vm, "nexus-lock") and running(vm, "nexus-comp"), vm.shot("pulled"))
        time.sleep(1)
        vm.type(PASSWORD + "\n")
        s.check("and unlocks", until(lambda: not running(vm, "nexus-lock"), 20))
        # A screen turned on the real graphics path, and back.
        time.sleep(3)
        upright = vm.screen()
        one = json.loads(nexus(vm, "outputs"))["outputs"][0]
        for turn in ("90", "180", "270", "normal"):
            said = nexus(vm, json.dumps({"cmd": "configure-outputs", "outputs": [
                {"name": one["name"], "enabled": True, "x": 0, "y": 0, "scale": one["scale"], "transform": turn}]}))
            time.sleep(4)
            now = json.loads(nexus(vm, "outputs"))["outputs"][0]
            w, h = one["rect"]["w"], one["rect"]["h"]
            want = (h, w) if turn in ("90", "270") else (w, h)
            s.check(f"turned {turn}: size", (now["rect"]["w"], now["rect"]["h"], now["transform"]) == (*want, turn), said)
            alike = same(vm.screen(), upright)
            s.check(f"turned {turn}: picture", alike > 0.95 if turn == "normal" else alike < 0.8,
                    vm.shot(f"turned-{turn}") + f" {alike:.2f}")
        vm.sh("systemctl poweroff")
    return s.finish()


PIN_CLIENT = """python3 -I -c 'import socket
s = socket.socket(socket.AF_UNIX); s.connect("/run/nexus-authd.sock")
s.sendall(b"".join(w.encode() + bytes(1) for w in {words})); s.shutdown(socket.SHUT_WR)
print(s.recv(64).decode(), end="")'"""


def pin():
    """A PIN on the installed system, the keyring, and a second polkit agent."""
    s = Scenario("login-pin")
    with installed_vm(s) as vm:
        vm.ready()
        vm.sh("systemctl is-system-running --wait", 150)
        _, out = vm.sh("grep -c pam_nexus_pin /etc/pam.d/greetd; grep -c pam_nexus_keyring /etc/pam.d/greetd; "
                       "systemctl is-active nexus-authd.socket; grep -c fprintd /etc/pam.d/common-auth")
        s.check("the PIN is set up and no finger is asked before passwords",
                out.split() == ["2", "1", "active", "0"], out)
        sign_in(s, vm, PASSWORD, "password: signs in")
        time.sleep(8)
        out = as_user(vm, "busctl --user get-property org.freedesktop.secrets "
                          "/org/freedesktop/secrets/collection/login org.freedesktop.Secret.Collection Locked")
        s.check("the login password opened the keyring", out.strip() == "b false", out)
        # polkit takes a registration only from inside the session.
        terminal(s, vm)
        vm.type('busctl call org.freedesktop.PolicyKit1 /org/freedesktop/PolicyKit1/Authority '
                'org.freedesktop.PolicyKit1.Authority RegisterAuthenticationAgent "(sa{sv})ss" '
                'unix-session 1 session-id s $XDG_SESSION_ID C /org/nexusos/Second >/tmp/nx-second 2>&1\n')
        until(lambda: vm.sh("test -s /tmp/nx-second")[0] == 0, 15)
        _, out = vm.sh("cat /tmp/nx-second")
        s.check("a second password window cannot register", "already exists" in out, out)
        out = as_user(vm, PIN_CLIENT.format(words=json.dumps(["set", USER, PASSWORD, "2468"])))
        s.check("the user sets a PIN", out.strip() == "ok", out)
        _, out = vm.sh("journalctl -b -u nexus-authd --no-pager | tail -5; ls /var/lib/nexus-authd")
        s.note(out.replace("\n", " | "))
        sign_in(s, vm, "2468", "PIN: signs in at the login screen")
        time.sleep(5)
        # Setting the PIN took the password, which the service still holds.
        out = as_user(vm, "busctl --user get-property org.freedesktop.secrets "
                          "/org/freedesktop/secrets/collection/login org.freedesktop.Secret.Collection Locked")
        s.check("PIN: the keyring is open", out.strip() == "b false", out)
        vm.key("meta_l", "l")
        s.check("locks", vm.wait_screen(lock_screen, 15) and until(lambda: running(vm, "nexus-lock"), 5))
        time.sleep(2)
        vm.type("2468\n")
        s.check("PIN: unlocks the lock screen", until(lambda: not running(vm, "nexus-lock"), 20), vm.shot("pin-unlocked"))
        terminal(s, vm)
        vm.type("pkexec /usr/bin/id -u > /tmp/nx-pk; echo $? > /tmp/nx-pk-status\n")
        s.check("pkexec opens the password window", vm.wait_screen(secure_prompt, 20), vm.shot("pin-window"))
        time.sleep(1)
        vm.type("1357\n")
        time.sleep(5)
        s.check("password window: a wrong PIN is refused",
                vm.sh("test ! -s /tmp/nx-pk && test ! -e /tmp/nx-pk-status")[0] == 0, vm.shot("pin-window-wrong"))
        vm.type("2468\n")
        done = until(lambda: vm.sh("test -e /tmp/nx-pk-status")[0] == 0, 20)
        _, out = vm.sh("cat /tmp/nx-pk-status /tmp/nx-pk")
        s.check("password window: the PIN is enough", done and out.split() == ["0", "0"], out)
        # As after a restart of the computer: the password first.
        vm.sh("rm -f /run/nexus-authd/*")
        sign_in(s, vm, "2468", "after a start: the PIN is not enough", want=False)
        _, out = vm.sh(f"journalctl -b --no-pager | grep -c -F -e '{PASSWORD}'")
        s.check("no password in the journal", out.split()[:1] == ["0"], out)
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
        desktop = steady(vm)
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
            s.check("after waking: the lock screen", vm.wait_screen(lock_screen, 30), vm.shot("woke"))
            time.sleep(2)
            vm.type(PASSWORD + "\n")
            s.check("unlock after sleep", vm.wait_screen(lambda *p: same(p, desktop) > 0.8, 30),
                    vm.shot("woke-unlocked"))
    return s.finish()


SOAK_APPS = ("nexus-files", "nexus-terminal", "nexus-calc", "nexus-calendar", "nexus-clock", "nexus-edit",
             "nexus-music", "nexus-photos", "nexus-settings", "nexus-tasks", "nexus-weather", "nexus-archive",
             "nexus-apps", "firefox")
# Memory each program holds alone or shares (KiB), and its open files.
SOAK_READ = """for n in nexus-comp nexus-shell nexus-session nexus-ask nexus-portal Xwayland; do
p=$(pgrep -o -x $n) || { echo $n 0 0 0; continue; }
echo $n $p $(awk '/^Pss:/{print $2}' /proc/$p/smaps_rollup) $(ls /proc/$p/fd | wc -l); done
awk '/^MemTotal/{t=$2} /^MemAvailable/{a=$2} END{print "used", 1, t-a, 0}' /proc/meminfo"""


def remote():
    """Remote desktop on an installed system with the real firewall and
    NetworkManager: one question for the password, then another computer (this
    one, with FreeRDP) sees the desktop. NEXUS_RDP says how to start it, on a
    screen of its own and ending by itself, such as
    `xvfb-run -a timeout 15 xfreerdp3`."""
    s = Scenario("login-remote")
    client = os.environ.get("NEXUS_RDP", "xfreerdp3").split()
    port, word = 13389, "remote-pass-12"

    def connect(password):
        return subprocess.run([*client, f"/v:127.0.0.1:{port}", "/u:asha", f"/p:{password}", "/cert:ignore"],
                              capture_output=True, text=True, timeout=60)

    def came():
        return vm.sh("journalctl -b -t nexus-comp --no-pager | grep -c 'remote connection .*from'")[1].strip()

    with installed_vm(s, forward=(port, 3389)) as vm:
        vm.ready()
        sign_in(s, vm, [PASSWORD], "signs in")
        time.sleep(5)
        s.check("closed before it is on", vm.sh("ss -Hltn | grep -q :3389 || nft list ruleset | grep -q 'dport 3389'")[0] != 0)
        vm.sh(f"""uuid=$(nmcli -t -f UUID,TYPE c show --active | grep ethernet | cut -d: -f1)
hash=$(printf {word} | iconv -t utf-16le | openssl md4 -provider legacy -provider default | sed 's/.*= //')
echo "busctl call org.nexusos.System1 /org/nexusos/System1 org.nexusos.System1 RemoteAllow sss asha $hash $uuid && nexus-msg '{{\\"cmd\\":\\"remote-start\\"}}'" >/tmp/allow.sh; chmod 644 /tmp/allow.sh""", check=True)
        terminal(s, vm)
        vm.type("sh /tmp/allow.sh\n")
        s.check("it asks for the password", vm.wait_screen(secure_prompt, 20), vm.shot("asks"))
        s.check("and is still closed", vm.sh("nft list ruleset | grep -q 'dport 3389'")[0] != 0)
        vm.type(PASSWORD + "\n")
        s.check("the port opens for the network in use", until(
            lambda: vm.sh("ss -Hltn | grep -q :3389 && nft list ruleset | grep -q 'dport 3389'")[0] == 0, 30),
            vm.sh("nft list ruleset | grep 3389; cat /tmp/allow.sh | cut -c1-90")[1].replace("\n", " | "))
        time.sleep(1)
        connect("not-the-password")
        s.check("a wrong password does not come in", came() == "0", came())
        time.sleep(4)  # after a wrong one nobody is let in for two seconds
        said = connect(word)
        s.check("the right one does", until(lambda: came() != "0", 10), (said.stdout + said.stderr)[-300:])
        vm.shot("connected")
        vm.sh("systemctl poweroff")
    return s.finish()


def soak():
    """A long working day in short: every app opened, used and closed, the
    menus, the lock, over and over for NEXUS_SOAK minutes. Nothing may end,
    fail or keep growing."""
    s = Scenario("login-soak")
    minutes = float(os.environ.get("NEXUS_SOAK", "60"))
    rounds = []

    def windows():
        try:
            return json.loads(nexus(vm, "windows"))["windows"]
        except (ValueError, KeyError):
            return []

    def read():
        return {n: (int(p), int(m), int(f)) for n, p, m, f in
                (l.split() for l in vm.sh(SOAK_READ)[1].splitlines() if len(l.split()) == 4)}

    with installed_vm(s) as vm:
        vm.ready()
        sign_in(s, vm, [PASSWORD], "signs in")
        time.sleep(15)
        missing, stuck = set(), set()
        end = time.monotonic() + minutes * 60
        while time.monotonic() < end:
            for app in SOAK_APPS:
                before = {w["id"] for w in windows()}
                as_user(vm, "cd; export WAYLAND_DISPLAY=$(basename $(ls $XDG_RUNTIME_DIR/nexus-wayland-*.sock | head -1) .sock"
                            f" | cut -c7-); setsid -f {app} >/dev/null 2>&1")
                if not until(lambda: {w["id"] for w in windows()} - before, 30):
                    missing.add(app)
                    continue
                time.sleep(1.5)
                vm.type("12")
                vm.key("meta_l", "up")
                time.sleep(0.5)
                vm.key("meta_l", "down")
                time.sleep(0.5)
            for keys in (("meta_l",), ("esc",), ("meta_l", "a"), ("esc",), ("meta_l", "tab"), ("esc",),
                         ("meta_l", "v"), ("esc",), ("meta_l", "l")):
                vm.key(*keys)
                time.sleep(1)
            time.sleep(3)
            vm.type(PASSWORD + "\n")
            if not until(lambda: not running(vm, "nexus-lock"), 20):
                stuck.add("the lock screen")
            for _ in range(3):
                for w in windows():
                    as_user(vm, f"NEXUS_SOCKET=$(ls $XDG_RUNTIME_DIR/nexus-wayland-*.sock | head -1) nexus-msg close {w['id']}")
                if until(lambda: not windows(), 8):
                    break
                # A question such as "Save?" keeps a window: answer it from outside.
                vm.sh(f"pkill -u {USER} -x nexus-edit; pkill -u {USER} -f firefox")
            stuck |= {w.get("app_id") or w.get("title", "?") for w in windows()}
            time.sleep(5)
            rounds.append(read())
            s.note(f"round {len(rounds)}: " + ", ".join(f"{n} {m // 1024} MB {f} files" for n, (_, m, f) in rounds[-1].items()))
        vm.shot("end")
        s.check("every app opens every time", not missing, " ".join(sorted(missing)))
        s.check("every window closes, every lock opens", not stuck, " ".join(sorted(stuck)))
        s.check("enough rounds to judge", len(rounds) >= 6, str(len(rounds)))
        middle = lambda values: sorted(values)[len(values) // 2]
        part = max(1, len(rounds) // 4)
        # The first round loads fonts, pictures and caches.
        early, late = rounds[1:1 + part], rounds[-part:]
        for name in rounds[0]:
            s.check(f"{name}: never restarted", len({r[name][0] for r in rounds}) == 1)
            was, now = (middle([r[name][1] for r in rs]) / 1024 for rs in (early, late))
            room = 80 if name == "used" else 12
            s.check(f"{name}: does not keep growing", now - was < room, f"{was:.0f} -> {now:.0f} MB")
            was, now = (middle([r[name][2] for r in rs]) for rs in (early, late))
            s.check(f"{name}: no open files left behind", now - was < 15, f"{was} -> {now}")
        _, out = vm.sh("coredumpctl list --no-pager --no-legend 2>/dev/null | tail -5; systemctl --failed --no-legend; "
                       "journalctl -b --no-pager | grep -E 'panicked|segfault|Out of memory|oom-kill' | tail -5")
        s.check("nothing crashed or failed", not out.strip(), out[-600:])
        vm.sh("systemctl poweroff")
    return s.finish()


def launch(vm, command):
    """Starts a program in the user's session, as the task bar would."""
    as_user(vm, "cd; export WAYLAND_DISPLAY=$(basename $(ls $XDG_RUNTIME_DIR/nexus-wayland-*.sock | head -1) .sock"
                f" | cut -c7-); setsid -f {command} >/dev/null 2>&1")


def share_of(vm, colour, room=40):
    """How much of the middle of the screen has this colour."""
    w, h, rgb = vm.screen()
    places = [(y * w + x) * 3 for y in range(h // 3, h * 2 // 3, 6) for x in range(w // 3, w * 2 // 3, 6)]
    return sum(all(abs(rgb[p + i] - colour[i]) < room for i in range(3)) for p in places) / len(places)


def extras():
    """Phone photos, an AppImage, and a program that eats all memory.
    NEXUS_EXTRAS is a folder with iphone.heic, web.avif and an AppImage."""
    s = Scenario("login-extras")
    with installed_vm(s, payload=os.environ["NEXUS_EXTRAS"]) as vm:
        vm.ready()
        sign_in(s, vm, [PASSWORD], "signs in")
        time.sleep(8)
        vm.sh("mkdir -p /run/p; modprobe 9pnet_virtio; mount -t 9p -o trans=virtio,ro nxp /run/p; "
              f"install -o {USER} -g {USER} -m 755 /run/p/* /home/{USER}/", check=True)

        def windows():
            try:
                return json.loads(nexus(vm, "windows"))["windows"]
            except (ValueError, KeyError):
                return []

        for name in ("iphone.heic", "web.avif"):
            launch(vm, f"nexus-photos ~/{name}")
            seen = until(lambda: share_of(vm, (0xE0, 0x60, 0x20)) > 0.8, 20)
            s.check(f"Photos shows {name}", seen, vm.shot(name))
            vm.sh(f"pkill -u {USER} -x nexus-photos")
            time.sleep(1)

        launch(vm, "nexus-apps ~/Test-1.2-x86_64.AppImage")
        s.check("the app manager opens the AppImage", until(windows, 20))
        time.sleep(3)
        vm.shot("appimage")
        vm.key("ret")
        entry = f"/home/{USER}/.local/share/applications/nexus-app-*.desktop"
        s.check("Install puts it in Start", until(lambda: vm.sh(f"ls {entry}")[0] == 0, 40), vm.shot("appimage-installed"))
        _, out = vm.sh(f"cat {entry}")
        s.note(out.replace("\n", " | ")[:400])
        vm.sh(f"pkill -u {USER} -x nexus-apps")
        time.sleep(1)
        vm.key("meta_l")
        time.sleep(1.5)
        # Search for the name it was installed under.
        name = next((l[5:] for l in out.splitlines() if l.startswith("Name=")), "test")
        vm.type(name.strip().lower())
        time.sleep(1.5)
        vm.shot("appimage-start")
        vm.key("ret")
        s.check("it starts from Start", until(lambda: vm.sh("test -s /tmp/nx-appimage-ran")[0] == 0, 20))
        vm.sh(f"pkill -u {USER} -x nexus-calc")

        terminal(s, vm)
        before = vm.sh("pgrep -x nexus-comp; pgrep -x nexus-shell; pgrep -o -x nexus-terminal")[1]
        vm.type("tail /dev/zero; echo ended > /tmp/nx-hog\n")
        start = time.monotonic()
        slowest, ended = 0.0, False
        while time.monotonic() - start < 150 and not ended:
            asked = time.monotonic()
            ended = vm.sh("test -e /tmp/nx-hog", 120)[0] == 0
            slowest = max(slowest, time.monotonic() - asked)
            time.sleep(0.5)
        s.check("a program that eats all memory is stopped", ended, f"{time.monotonic() - start:.0f} s")
        s.check("the computer answers all the while", slowest < 10, f"slowest answer {slowest:.1f} s")
        after = vm.sh("pgrep -x nexus-comp; pgrep -x nexus-shell; pgrep -o -x nexus-terminal")[1]
        s.check("the desktop and the terminal live on", before == after, f"{before.split()} {after.split()}")
        vm.shot("after-hog")
        s.note(vm.sh("journalctl -b --no-pager | grep -iE 'oom|out of memory' | tail -4; free -m")[1].replace("\n", " | "))
        vm.sh("systemctl poweroff")
    return s.finish()


if __name__ == "__main__":
    which = sys.argv[1:] or ["live", "installed", "accounts", "monitors", "pin", "sleep"]
    results = [{"live": live_boot, "installed": installed, "accounts": accounts, "monitors": monitors, "pin": pin, "sleep": sleep, "soak": soak, "extras": extras, "remote": remote}[name]() for name in which]
    sys.exit(0 if all(results) else 1)
