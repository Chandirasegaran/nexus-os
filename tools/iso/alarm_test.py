"""An alarm wakes a sleeping computer, in QEMU.

    python3 -B tools/iso/alarm_test.py ISO OUT BINS [--live]

A released ISO is installed onto an image file, and the programs in BINS
(nexus-remind, nexus-system-helper) and this tree's polkit policy are put over
the installed ones. An alarm is set a few minutes ahead, the screen is locked
and the computer is put to sleep. Nothing wakes it but its own clock: the test
never sends a wake-up. `--live` skips the installation and the lock screen
(the live system has no password), for a quicker look.

Needs KVM (`NEXUS_VM_CPU=max` and patience without it), qemu-system-x86 and
OVMF. The guest's hardware clock is in local time, as on our installs. There is
no lid in the virtual machine, and the sound goes nowhere.
"""
import argparse, base64, json, os, shutil, subprocess, sys, time

ap = argparse.ArgumentParser()
ap.add_argument("iso")
ap.add_argument("out")
ap.add_argument("bins")
ap.add_argument("--live", action="store_true")
ARGS = ap.parse_args()
OUT = os.path.abspath(ARGS.out)
KVM = os.path.exists("/dev/kvm")
SLOW = 1 if KVM else 5
os.environ["NEXUS_ISO"] = os.path.abspath(ARGS.iso)
os.environ["NEXUS_VM_DIR"] = os.path.join(OUT, "work")
os.environ.pop("NEXUS_TEST_BIN", None)
sys.dont_write_bytecode = True

import vmlib  # noqa: E402
from vmlib import VM, qcow2, login_screen  # noqa: E402
from install_test import PASSWORD, USER, Scenario, answers, install  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
POLICY = os.path.join(HERE, "../../distro/overlay/usr/share/polkit-1/actions/org.nexusos.system.policy")

# The agent on the second serial port: a virtio port does not come back after
# sleep.
vmlib.AGENT = r"""[Unit]
Description=Alarm test agent
[Service]
Type=exec
ExecStart=/bin/bash -c 'for i in $$(seq 300); do [ -c /dev/ttyS1 ] && break; sleep 0.1; done; exec 3<>/dev/ttyS1; stty raw -echo <&3; echo NX_READY >&3; while IFS= read -r line <&3; do printf %%s "$$line" | base64 -d >/run/nx.sh; bash /run/nx.sh </dev/null >&3 2>&1 3>&-; s=$$?; echo >&3; echo "NX_EXIT $$s" >&3; done'
"""
_popen = subprocess.Popen


def _machine(cmd, *a, **k):
    if isinstance(cmd, list) and cmd and cmd[0] == "qemu-system-x86_64":
        cmd = list(cmd)
        i = cmd.index("virtio-serial-pci")
        del cmd[i - 1:i + 1]
        cmd[cmd.index("virtserialport,chardev=agent,name=nx")] = "isa-serial,chardev=agent"
        if not KVM:
            cmd.remove("-enable-kvm")
        cmd += ["-audiodev", "none,id=a0", "-device", "intel-hda", "-device", "hda-duplex,audiodev=a0"]
    return _popen(cmd, *a, **k)


subprocess.Popen = _machine


def until(test, limit):
    end = time.monotonic() + limit * SLOW
    while time.monotonic() < end:
        if test():
            return True
        time.sleep(1)
    return False


def status(vm):
    return vm.qmp.cmd("query-status")["return"]["status"]


class Desktop:
    def __init__(self, vm, user):
        self.vm, self.user = vm, user

    def root(self, script, limit=60, check=False):
        return self.vm.sh(script, limit * SLOW, check=check)

    def person(self, script):
        """With the person's session bus."""
        line = base64.b64encode(script.encode()).decode()
        return self.root(f"u=$(id -u {self.user}); echo {line} | base64 -d | runuser -u {self.user} -- "
                         "env XDG_RUNTIME_DIR=/run/user/$u DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$u/bus "
                         "sh 2>&1")[1]

    def running(self, program):
        return self.root(f"pgrep -u {self.user} -x {program} >/dev/null")[0] == 0

    def wakes(self):
        out = self.root("systemctl list-units --all --plain --full --no-legend 'nexus-wake-*.timer'")[1]
        return [line.split()[0] for line in out.splitlines() if line.startswith("nexus-wake-")]

    def alarm(self, at, on=True):
        """The Clock's file with one alarm at `at`, and the service told."""
        local = self.root(f"date -d @{at} +'%-H %-M'", check=True)[1].split()
        data = {"alarms": [{"id": 1, "hour": int(local[0]), "minute": int(local[1]), "days": 0,
                            "label": "Wake test", "sound": "", "snooze": 5, "on": on,
                            "since": int(self.root("date +%s")[1])}]}
        text = base64.b64encode(json.dumps(data).encode()).decode()
        self.person(f"d=$HOME/.local/share/nexus/clock; mkdir -p $d; echo {text} | base64 -d >$d/clock.json; "
                    "systemctl --user start --no-block nexus-remind.service")

    def last_look(self):
        out = self.person("cat $HOME/.local/share/nexus/remind/state.json")
        try:
            said = json.loads(out.strip())["last"]
        except (ValueError, KeyError):
            return 0.0
        return float(self.root(f"date -d '{said}' +%s.%N")[1].strip() or 0)


def test(s, vm, user, live):
    d = Desktop(vm, user)
    d.root("mkdir -p /run/nxp; modprobe 9pnet_virtio; mount -t 9p -o trans=virtio,version=9p2000.L,ro nxp /run/nxp", check=True)
    d.root("install -m755 /run/nxp/nexus-remind /usr/bin/nexus-remind; "
           "install -m755 /run/nxp/nexus-system-helper /usr/libexec/nexus-system-helper; "
           "install -m644 /run/nxp/org.nexusos.system.policy /usr/share/polkit-1/actions/; "
           f"systemctl stop nexus-system.service; pkill -x nexus-remind; true", check=True)
    time.sleep(3)
    s.check("the hardware clock is in local time",
            d.root("timedatectl show -p LocalRTC --value")[1].strip() == "yes")

    at = (int(d.root("date +%s")[1]) // 60 + 10) * 60
    d.alarm(at)
    s.check("an alarm sets one wake", until(lambda: len(d.wakes()) == 1, 60), d.wakes())
    d.alarm(at, on=False)
    s.check("switched off, the wake is gone", until(lambda: not d.wakes(), 60), d.wakes())

    # Far enough for the machine to be asleep before the wake.
    at = (int(d.root("date +%s")[1]) // 60 + 3 + (SLOW > 1) * 2) * 60
    d.alarm(at)
    s.check("set again", until(lambda: len(d.wakes()) == 1, 60), d.wakes())
    s.check("30 s before the alarm", d.wakes()[0].split("-")[3] == str(at - 30), d.wakes())
    if not live:
        vm.key("meta_l", "l")
        s.check("the screen is locked", until(lambda: d.running("nexus-lock"), 20), vm.shot("locked"))
    d.root("systemd-run --quiet --collect --on-active=2 systemctl suspend")
    s.check("the computer sleeps", until(lambda: status(vm) == "suspended", 90), status(vm))
    began = time.monotonic()
    woke = until(lambda: status(vm) == "running", 400)
    s.check("it wakes by itself", woke, f"after {time.monotonic() - began:.0f} s")
    if not woke:
        return
    d.root("true", 120)
    now = float(d.root("date +%s.%N")[1])
    s.check("before the alarm", at - 45 <= now <= at, f"{at - now:.1f} s before")
    s.check("the lid lock is held",
            until(lambda: "handle-lid-switch" in d.root("COLUMNS=250 systemd-inhibit --list --no-legend --no-pager")[1]
                  and "Clock" in d.root("COLUMNS=250 systemd-inhibit --list --no-legend --no-pager")[1], 30),
            d.root("COLUMNS=250 systemd-inhibit --list --no-legend --no-pager")[1])
    rang = until(lambda: d.last_look() >= at, 90)
    late = d.last_look() - at
    s.check("the alarm rings on time", rang and late < 5 * SLOW, f"{late:.1f} s after its time")
    s.check("a sound plays", until(lambda: "Stream/Output/Audio" in d.person("pw-dump"), 20))
    if not live:
        s.check("still locked", d.running("nexus-lock"))
    time.sleep(3)
    vm.shot("ringing")
    s.check("the ringing over, the lid lock is let go",
            until(lambda: "Clock" not in d.root("COLUMNS=250 systemd-inhibit --list --no-legend --no-pager")[1], 180))
    s.check("no wake is left behind", until(lambda: not d.wakes(), 60), d.wakes())

    d.alarm(int(d.root("date +%s")[1]) // 60 * 60 + 3600)
    s.check("a later alarm", until(lambda: len(d.wakes()) == 1, 60), d.wakes())
    d.root(f"loginctl terminate-user {user}")
    s.check("signing out drops the wake", until(lambda: not d.wakes(), 60), d.wakes())
    s.note(d.root("journalctl -b --no-pager | grep -E 'nexus-remind|nexus-system' | tail -15")[1].replace("\n", " | "))


def main():
    s = Scenario("alarm")
    payload = s.path("payload")
    os.makedirs(payload)
    for name in ("nexus-remind", "nexus-system-helper"):
        shutil.copy(os.path.join(ARGS.bins, name), payload)
    shutil.copy(POLICY, payload)
    disk = qcow2(s.path("disk.qcow2"), "32G")
    vars_file = s.path("vars.fd")
    if ARGS.live:
        with VM(s.dir, "live", "uefi", [disk], vars_file=vars_file, iso=os.environ["NEXUS_ISO"], payload=payload) as vm:
            vm.ready(300 * SLOW)
            vm.sh("systemctl is-system-running --wait", 300 * SLOW)
            d = Desktop(vm, "")
            who = lambda: vm.sh("ps -C nexus-shell -o user:32= | head -1", 60 * SLOW)[1].strip()
            if not until(who, 120):
                s.check("the live desktop is there", False, vm.shot("no-desktop"))
                s.note(vm.sh("ps -eo user,comm | grep -E 'nexus|greetd'; journalctl -b --no-pager -t nexus-session "
                             "-t nexus-comp -t greetd | tail -20", 60 * SLOW)[1])
                return 1
            user = who()
            time.sleep(15)
            test(s, vm, user, True)
    else:
        with VM(s.dir, "installer", "uefi", [disk], vars_file=vars_file, iso=os.environ["NEXUS_ISO"]) as vm:
            vm.ready(300 * SLOW)
            vm.sh("systemctl is-system-running --wait; udevadm settle", 200 * SLOW)
            install(s, vm, answers())
            vm.sh("systemd-run --on-active=2 systemctl poweroff")
            vm.proc.wait(200 * SLOW)
        with VM(s.dir, "installed", "uefi", [disk], vars_file=vars_file, payload=payload) as vm:
            vm.ready(300 * SLOW)
            vm.sh("systemctl is-system-running --wait", 250 * SLOW)
            assert vm.wait_screen(login_screen, 120 * SLOW), "no login screen"
            time.sleep(3)
            vm.type(PASSWORD + "\n")
            d = Desktop(vm, USER)
            s.check("signed in", until(lambda: d.running("nexus-shell"), 90), vm.shot("desktop"))
            time.sleep(15)
            test(s, vm, USER, False)
    return 0 if s.finish() else 1


sys.exit(main())
