"""Long use of NexusOS in QEMU: many hours, sleep and wake, little memory, a
full disk. Needs KVM and nothing from the repository but this folder.

    python3 -B tools/iso/long_test.py ISO OUT [--hours 5.5] [--seed N]
    python3 -B tools/iso/long_test.py --selftest     # the growth judgement only

The released ISO is installed onto an image file first (the live system has no
password and refuses to lock), and the installed system is used as a person
would. Nothing in the image is changed. The guest agent talks over a second
serial port, because a virtio port does not come back after sleep.

OUT gets result.txt, result.json, samples.csv and a few screenshots.
"""
import argparse, json, math, os, random, shutil, signal, subprocess, sys, time, traceback

# A process may grow by this much (MB of PSS and swap) over the judged time.
# Caches of fonts and pictures fill up once by about 12 MB (see the soak test),
# so a clear rise beyond that is not a cache.
LIMITS = {"pss": 15.0, "used": 150.0, "fd": 30.0, "threads": 10.0}
JUDGE_SAMPLES, JUDGE_HOURS = 8, 0.75


def judge(points, limit):
    """points: [(hours, value)]. Slope by Theil-Sen (the median of the slopes
    of all pairs), trend by Mann-Kendall. Fails when the rise is both clear and
    larger than `limit` over the judged time."""
    n = len(points)
    if n < 2:
        return {"n": n, "judged": False, "slope": 0.0, "rise": 0.0, "z": 0.0, "fail": False}
    slopes, s = [], 0
    for i, (t, v) in enumerate(points):
        for u, w in points[i + 1:]:
            if u > t:
                slopes.append((w - v) / (u - t))
            s += (w > v) - (w < v)
    slopes.sort()
    m = len(slopes)
    slope = (slopes[(m - 1) // 2] + slopes[m // 2]) / 2 if m else 0.0
    span = points[-1][0] - points[0][0]
    z = (s - (s > 0) + (s < 0)) / math.sqrt(n * (n - 1) * (2 * n + 5) / 18)
    judged = n >= JUDGE_SAMPLES and span >= JUDGE_HOURS
    rise = slope * span
    return {"n": n, "judged": judged, "slope": round(slope, 3), "rise": round(rise, 2), "z": round(z, 2),
            "fail": bool(judged and z > 2.6 and rise > limit)}


def selftest():
    rng = random.Random(1)
    hours = [i / 6 for i in range(30)]
    series = {
        "flat": ([(t, 30.0) for t in hours], False),
        "noisy flat": ([(t, 30 + rng.uniform(-6, 6)) for t in hours], False),
        "one step": ([(t, 30.0 if i < 8 else 40.0) for i, t in enumerate(hours)], False),
        "leak": ([(t, 30 + 8 * t) for t in hours], True),
        "noisy leak": ([(t, 30 + 8 * t + rng.uniform(-6, 6)) for t in hours], True),
        "shrinking": ([(t, 90 - 8 * t) for t in hours], False),
        "too short": ([(t / 10, 30 + 800 * t) for t in hours[:5]], False),
    }
    bad = 0
    for name, (points, want) in series.items():
        got = judge(points, LIMITS["pss"])
        bad += got["fail"] != want
        print(f"[{'ok' if got['fail'] == want else 'FAIL'}] {name}: {got}")
    return 1 if bad else 0


if __name__ == "__main__" and "--selftest" in sys.argv:
    sys.exit(selftest())

ap = argparse.ArgumentParser()
ap.add_argument("iso")
ap.add_argument("out")
ap.add_argument("--hours", type=float, default=5.5, help="whole run, the installation included")
ap.add_argument("--seed", type=int, default=None)
ARGS = ap.parse_args()
OUT = os.path.abspath(ARGS.out)
WORK = OUT.rstrip("/") + ".work"  # disk images, not part of the result
os.environ["NEXUS_ISO"] = os.path.abspath(ARGS.iso)
os.environ["NEXUS_VM_DIR"] = WORK
os.environ.pop("NEXUS_TEST_BIN", None)
sys.dont_write_bytecode = True

import vmlib  # noqa: E402
from vmlib import VM, qcow2, close, login_screen  # noqa: E402
from install_test import PASSWORD, USER, Scenario, answers, install  # noqa: E402

# The agent on the second serial port, in place of vmlib's virtio port.
vmlib.AGENT = r"""[Unit]
Description=Long test agent
[Service]
Type=exec
ExecStart=/bin/bash -c 'for i in $$(seq 300); do [ -c /dev/ttyS1 ] && break; sleep 0.1; done; exec 3<>/dev/ttyS1; stty raw -echo <&3; echo NX_READY >&3; while IFS= read -r line <&3; do printf %%s "$$line" | base64 -d >/run/nx.sh; timeout 1200 bash /run/nx.sh </dev/null >&3 2>&1 3>&-; s=$$?; echo >&3; echo "NX_EXIT $$s" >&3; done'
"""
_popen = subprocess.Popen


def _serial_agent(cmd, *a, **k):
    if isinstance(cmd, list) and cmd and cmd[0] == "qemu-system-x86_64":
        cmd = list(cmd)
        i = cmd.index("virtio-serial-pci")
        del cmd[i - 1:i + 1]
        cmd[cmd.index("virtserialport,chardev=agent,name=nx")] = "isa-serial,chardev=agent"
    return _popen(cmd, *a, **k)


subprocess.Popen = _serial_agent


class Guest(VM):
    """Every command has a number, so a late answer is never taken for the next."""
    number = 0

    def sh(self, script, limit=120, each=None, check=False):
        self.number += 1
        mark = f"NX_BEGIN {self.number}"
        self.agent.settimeout(30)
        import base64
        self.agent.sendall(base64.b64encode(f"echo {mark}\n{script}".encode()) + b"\n")
        deadline, out, began = time.monotonic() + limit, [], False
        while True:
            line = self.line(deadline)
            if not began:
                began = line.endswith(mark)
                continue
            if line.startswith("NX_EXIT "):
                status, text = int(line.split()[1]), "\n".join(out).rstrip("\n")
                log = os.path.join(self.out, f"{self.name}.commands.log")
                if os.path.exists(log) and os.path.getsize(log) > 3 << 20:
                    os.replace(log, log + ".old")
                with open(log, "a") as f:
                    f.write(f"$ {script[:400]}\n{text[-2000:]}\n-> {status}\n")
                if check and status:
                    raise RuntimeError(f"guest command failed ({status}): {script[:300]}\n{text[-1000:]}")
                return status, text
            out.append(line)
            if each:
                each(line)


# Programs inside the guest.
SAMPLE = r'''
import json, os, re, subprocess
procs = {}
threads = 0
for p in os.listdir("/proc"):
    if not p.isdigit():
        continue
    try:
        status = open(f"/proc/{p}/status").read()
        threads += int(re.search(r"Threads:\s+(\d+)", status).group(1))
        name = os.path.basename(os.readlink(f"/proc/{p}/exe")).split(" ")[0]
        if not (name.startswith(("nexus-", "xdg-desktop-portal")) or name == "Xwayland"):
            continue
        roll = open(f"/proc/{p}/smaps_rollup").read()
        kb = sum(int(x) for x in re.findall(r"^(?:Pss|SwapPss):\s+(\d+)", roll, re.M))
        e = procs.setdefault(name, {"pss": 0, "fd": 0, "threads": 0})
        e["pss"] += kb / 1024
        e["fd"] += len(os.listdir(f"/proc/{p}/fd"))
        e["threads"] += int(re.search(r"Threads:\s+(\d+)", status).group(1))
    except (OSError, AttributeError):
        pass
m = {k: int(v.split()[0]) for k, v in (l.split(":", 1) for l in open("/proc/meminfo"))}
errors = subprocess.run("journalctl -b -p 3 -q --no-pager | wc -l", shell=True, capture_output=True, text=True).stdout
print(json.dumps({"procs": procs, "used": (m["MemTotal"] - m["MemAvailable"]) / 1024,
                  "swap": (m["SwapTotal"] - m["SwapFree"]) / 1024, "threads": threads,
                  "fds": int(open("/proc/sys/fs/file-nr").read().split()[0]),
                  "journal_errors": int(errors.strip() or 0)}))
'''
BALLAST = r'''
import ctypes, os, sys, time
keep = [os.urandom(1 << 20) for _ in range(int(sys.argv[1]))]
ctypes.CDLL(None).mlockall(1)
time.sleep(3600)
'''
HOG = r'''
import os, time
keep, n = [], 0
while True:
    if not os.path.exists("/tmp/nx-hog-stop") and len(keep) < 400:
        keep.append(os.urandom(20 << 20))
    n += 1
    open("/tmp/nx-hog-count", "w").write(str(n))
    time.sleep(0.4)
'''
# Fills the screen with magenta: a colour that no lock screen has.
MARKER = "clear\nprintf '\\033[48;2;255;0;255m%*s' 30000 ''\nsleep 3000\n"
CRASH = "panicked|segfault|general protection|core dumped|Out of memory|oom-kill|BUG: |Oops:"

# program, what is typed into it
APPS = [("nexus-files", ""), ("nexus-terminal", "echo long test\n"), ("nexus-calc", "6*7\n"),
        ("nexus-calendar", ""), ("nexus-clock", ""), ("nexus-edit", "some words for the editor\n"),
        ("nexus-music", "abc"), ("nexus-photos", ""), ("nexus-settings", ""), ("nexus-tasks", "abc"),
        ("nexus-weather", ""), ("nexus-archive", ""), ("nexus-apps", ""), ("nexus-remote", ""),
        ("nexus-snip", "")]
PAGES = ["display", "sound", "network", "bluetooth", "colours", "mouse", "keyboard", "power", "privacy",
         "apps", "about", "update"]


def differ(a, b):
    """The share of sampled pixels that are not the same on two screen dumps."""
    places = range(0, len(a) - 2, 3 * 97)
    return sum(not close(a[i:i + 3], b[i:i + 3]) for i in places) / len(places)


class Lost(Exception):
    """The virtual machine is gone or no longer answers: nothing more to do."""


class Run:
    def __init__(self):
        self.seed = ARGS.seed if ARGS.seed is not None else random.SystemRandom().randrange(1 << 30)
        self.rng = random.Random(self.seed)
        self.start = time.monotonic()
        self.end = self.start + ARGS.hours * 3600
        self.failures, self.soft, self.counts, self.rows, self.notes = {}, {}, {}, [], []
        self.shots = 0
        self.vm = None
        self.pids = {}
        self.said = time.monotonic()
        self.opened = set()

    # -- reporting ---------------------------------------------------------
    def log(self, text):
        print(f"[{(time.monotonic() - self.start) / 60:7.1f} min] {text}", flush=True)

    def count(self, what, n=1):
        self.counts[what] = self.counts.get(what, 0) + n

    def fail(self, what, detail="", shot=True):
        """A failed requirement."""
        first = what not in self.failures
        e = self.failures.setdefault(what, {"times": 0, "first_min": round((time.monotonic() - self.start) / 60, 1),
                                            "detail": str(detail)[-800:]})
        e["times"] += 1
        self.log(f"FAIL {what}: {str(detail)[-300:]}")
        if shot and (first or e["times"] <= 3):
            self.shot(f"fail-{len(self.failures)}-{e['times']}")

    def trouble(self, what, detail=""):
        """A step of the test that did not work; counted, not a verdict."""
        e = self.soft.setdefault(what, {"times": 0, "detail": str(detail)[-400:]})
        e["times"] += 1
        if e["times"] <= 3:
            self.log(f"trouble: {what}: {str(detail)[-200:]}")

    def shot(self, name):
        if self.shots >= 100 or not self.vm:
            return None
        try:
            self.shots += 1
            return self.vm.shot(name)
        except Exception as e:  # noqa: BLE001 - a picture must never end the run
            self.trouble("screenshot", e)

    def read_screen(self, name):
        """The words on the screen, when tesseract is on the host."""
        path = self.shot(name)
        if not path or not shutil.which("tesseract"):
            return None
        return subprocess.run(["tesseract", path, "-"], capture_output=True, text=True).stdout.lower()

    # -- the guest ---------------------------------------------------------
    def sh(self, script, limit=60):
        try:
            return self.vm.sh(script, limit)
        except (TimeoutError, ConnectionError, OSError) as e:
            if self.vm.proc.poll() is not None:
                raise Lost(f"QEMU ended: {e}")
            try:
                self.vm.sh("true", 90)
            except (TimeoutError, ConnectionError, OSError):
                raise Lost(f"the guest does not answer: {e}")
            self.trouble("guest command", f"{script[:80]}: {e}")
            return 124, ""

    def put(self, path, text, owner=USER):
        import base64
        b = base64.b64encode(text.encode()).decode()
        self.sh(f"mkdir -p {os.path.dirname(path)}; echo {b} | base64 -d >{path}; chown {owner}: {path}")

    def until(self, test, limit=20, step=0.5):
        end = time.monotonic() + limit
        while True:
            if test():
                return True
            if time.monotonic() > end:
                return False
            time.sleep(step)

    def running(self, name):
        return self.sh(f"pgrep -u {USER} -x {name} >/dev/null")[0] == 0

    def msg(self, command):
        status, text = self.sh(f"u=$(id -u {USER}); s=$(ls /run/user/$u/nexus-wayland-*.sock | tail -1); "
                               f"runuser -u {USER} -- env NEXUS_SOCKET=$s timeout 10 nexus-msg {command}", 30)
        try:
            return json.loads(text.strip().splitlines()[-1])
        except (ValueError, IndexError):
            self.trouble("nexus-msg", f"{command}: {status} {text}")
            return {}

    def windows(self):
        return self.msg("windows").get("windows", [])

    def launch(self, command):
        """A program in the person's session, with the shell's environment."""
        self.put("/run/nx-launch.sh", f"cd; setsid -f {command} >/dev/null 2>&1 </dev/null\n", "root")
        self.sh(f"p=$(pgrep -u {USER} -o -x nexus-shell); xargs -0 sh -c "
                f"'exec runuser -u {USER} -- env \"$@\" sh /run/nx-launch.sh' _ </proc/$p/environ")

    def open(self, command, typed="", maximize=False):
        before = {w["id"] for w in self.windows()}
        self.launch(command)
        if not self.until(lambda: {w["id"] for w in self.windows()} - before, 30, 1):
            return False
        time.sleep(1.5)
        if typed:
            self.vm.type(typed)
            time.sleep(0.5)
        if maximize:
            self.vm.key("meta_l", "up")
            time.sleep(1)
        return True

    def close_all(self):
        for _ in range(2):
            self.vm.key("esc")
        for attempt in range(3):
            left = self.windows()
            if not left:
                return
            for w in left:
                self.msg(f"close {w['id']}")
            if self.until(lambda: not self.windows(), 8, 1):
                return
            # A question such as "Save?" keeps a window.
            self.vm.key("esc")
            self.sh(f"pkill -u {USER} -x nexus-edit; pkill -u {USER} -x nexus-terminal")
        self.trouble("windows that would not close", [w.get("app_id") for w in self.windows()])

    # -- actions of the loop -----------------------------------------------
    def a_app(self):
        program, typed = self.rng.choice(APPS)
        if self.sh(f"command -v {program}")[0] != 0:
            return
        if program == "nexus-snip":  # covers the screen, no window
            self.launch(program)
            time.sleep(3)
            self.vm.key("esc")
            time.sleep(1)
            self.sh(f"pkill -u {USER} -x nexus-snip")
            return
        if len(self.windows()) >= 4:
            self.close_all()
        if not self.open(program, typed):
            # Again after a clean desktop: single-instance apps reuse a window.
            self.close_all()
            if not self.open(program, typed):
                self.fail(f"{program} does not open")
                return
        self.count("apps opened")
        self.opened.add(program)

    def a_window(self):
        keys = self.rng.choice([("meta_l", "left"), ("meta_l", "right"), ("meta_l", "up"), ("meta_l", "down"),
                                ("meta_l", "d"), ("alt", "tab")])
        self.vm.key(*keys)
        time.sleep(1)
        self.count("snaps and switches")

    def a_workspace(self):
        for keys in (("meta_l", "ctrl", "d"), ("meta_l", "ctrl", "left"), ("meta_l", "ctrl", "right"),
                     ("meta_l", "ctrl", "f4")):
            self.vm.key(*keys)
            time.sleep(1)
        self.count("workspaces")

    def a_panel(self):
        keys = self.rng.choice([("meta_l",), ("meta_l", "tab"), ("meta_l", "a"), ("meta_l", "n"),
                                ("meta_l", "v"), ("meta_l", "s")])
        self.vm.key(*keys)
        time.sleep(1.5)
        if keys in (("meta_l",), ("meta_l", "s")):
            self.vm.type(self.rng.choice(["cal", "files", "set", "6*7", "zzz"]))
            time.sleep(1.5)
        self.vm.key("esc")
        time.sleep(0.5)
        self.vm.key("esc")
        time.sleep(0.5)
        self.count("Start, search, overview and panels")

    def a_files(self):
        d = f"/home/{USER}/nx-long/files"
        self.sh(f"runuser -u {USER} -- sh -c 'mkdir -p {d}; rm -rf {d}/*; for i in 1 2 3; do "
                f"head -c 300000 /dev/urandom >{d}/file$i.bin; done'")
        self.close_all()
        if not self.open(f"nexus-files {d}"):
            self.fail("nexus-files does not open")
            return
        number = lambda: int(self.sh(f"ls {d} | wc -l")[1].strip() or 0)
        for keys in (("ctrl", "a"), ("ctrl", "c"), ("ctrl", "v")):
            self.vm.key(*keys)
            time.sleep(0.7)
        if not self.until(lambda: number() == 6, 10, 1):
            self.trouble("Files: copy and paste", f"{number()} files")
        self.vm.key("ctrl", "a")
        time.sleep(0.5)
        self.vm.key("delete")
        if not self.until(lambda: number() == 0, 10, 1):
            self.trouble("Files: delete", f"{number()} files")
        else:
            self.count("files copied and deleted")
        self.close_all()
        self.sh(f"rm -rf /home/{USER}/.local/share/Trash/*")

    def a_settings(self):
        for page in self.rng.sample(PAGES, 3):
            self.launch(f"nexus-settings --page {page}")
            time.sleep(3)
            self.count("settings pages")
        if not self.windows():
            self.fail("nexus-settings does not open")

    # -- lock and sleep ----------------------------------------------------
    def magenta(self):
        try:
            w, h, rgb = self.vm.screen()
        except (OSError, ValueError, IndexError):
            return None
        places = range(0, w * h * 3 - 2, 3 * 101)
        return sum(close(rgb[i:i + 3], (255, 0, 255), 40) for i in places) / len(places)

    def marker(self):
        """A maximized window that would be seen if anything of the desktop were."""
        self.close_all()
        self.put("/run/nx-marker.sh", MARKER, "root")
        if not self.open("nexus-terminal", "sh /run/nx-marker.sh\n", maximize=True):
            self.fail("nexus-terminal does not open")
            return False
        if not self.until(lambda: (self.magenta() or 0) > 0.2, 10):
            self.trouble("the marker window is not seen", self.magenta())
            self.shot("marker")
            return False
        return True

    def hidden(self, seconds, when):
        """No screen dump shows the desktop."""
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            share = self.magenta()
            if share is not None:
                self.count("screen dumps while locked")
                if share > 0.005:
                    self.fail(f"the desktop is seen {when}", f"{share:.3f} of the screen")
                    return
            time.sleep(0.3)

    def lock_screen(self):
        def seen(w, h, rgb):
            white = sum(min(rgb[(y * w + x) * 3:(y * w + x) * 3 + 3]) > 242
                        for y in range(h * 14 // 100, h * 30 // 100, 2) for x in range(w // 2 - 150, w // 2 + 150, 2))
            return white > 600 or login_screen(w, h, rgb)
        return self.vm.wait_screen(seen, 30)

    def unlock(self, wrong):
        if wrong:
            self.vm.type("not the password\n")
            time.sleep(6)
            if not self.running("nexus-lock"):
                self.fail("the lock screen opened by itself or with a wrong password")
                return
            self.hidden(1, "after a wrong password")
            self.count("wrong passwords refused")
        self.vm.type(PASSWORD + "\n")
        if not self.until(lambda: not self.running("nexus-lock"), 30, 1):
            self.shot("unlock-slow")
            self.vm.key("esc")
            time.sleep(1)
            self.vm.type(PASSWORD + "\n")
            if not self.until(lambda: not self.running("nexus-lock"), 30, 1):
                self.fail("the right password does not unlock")
                self.sh("pkill -KILL -x nexus-lock; loginctl unlock-sessions")
                return
            self.trouble("unlocking needed a second try")
        time.sleep(1.5)
        if (self.magenta() or 0) < 0.2:
            self.trouble("the desktop after unlocking has no marker", self.magenta())
        self.count("unlocks")

    def a_lock(self):
        if not self.marker():
            return
        self.vm.key("meta_l", "l")
        if not self.until(lambda: self.running("nexus-lock"), 15) or not self.lock_screen():
            self.fail("Win+L does not lock")
            return
        time.sleep(1)
        self.hidden(self.rng.uniform(3, 20), "while locked")
        if not self.running("nexus-lock"):
            self.fail("the lock screen opened by itself")
            return
        self.count("locks")
        self.unlock(self.rng.random() < 0.4)
        self.close_all()

    def a_sleep(self):
        if not self.marker():
            return
        self.sh("systemd-run --quiet --collect --on-active=2 systemctl suspend")
        state = lambda: self.vm.qmp.cmd("query-status")["return"]["status"]
        if not self.until(lambda: state() == "suspended", 60):
            self.fail("the computer does not go to sleep", state())
            self.vm.key("esc")
            if self.running("nexus-lock"):
                self.unlock(False)
            return
        time.sleep(self.rng.uniform(3, 40))
        self.vm.qmp.cmd("system_wakeup")
        self.hidden(8, "after waking")
        try:
            self.vm.sh("true", 60)
        except (TimeoutError, ConnectionError, OSError) as e:
            self.shot("no-wake")
            raise Lost(f"the computer does not wake: {e}")
        self.vm.key("shift")
        if not self.running("nexus-lock") or not self.lock_screen():
            self.fail("not locked after waking")
            return
        self.hidden(2, "after waking")
        self.count("sleeps and wakes")
        time.sleep(1)
        self.unlock(self.rng.random() < 0.25)
        self.close_all()

    # -- samples -----------------------------------------------------------
    def check_crashes(self):
        _, out = self.sh(f"journalctl -b -q --no-pager | grep -E '{CRASH}' | tail -8; "
                         "command -v coredumpctl >/dev/null && coredumpctl list --no-pager --no-legend 2>/dev/null | tail -5", 90)
        if out.strip():
            self.fail("a crash in the journal", out.strip())
        for name in ("nexus-comp", "nexus-shell"):
            pid = self.sh(f"pgrep -u {USER} -o -x {name}")[1].strip()
            if not pid:
                self.fail(f"{name} is not running")
            elif self.pids.setdefault(name, pid) != pid:
                self.fail(f"{name} was restarted", f"{self.pids[name]} -> {pid}")
                self.pids[name] = pid

    def sample(self, phase="use"):
        self.close_all()
        time.sleep(20)
        status, out = self.sh("python3 -I /root/nx-sample.py", 90)
        try:
            data = json.loads(out.strip().splitlines()[-1])
        except (ValueError, IndexError):
            self.trouble("sample", f"{status} {out}")
            return
        row = {"minutes": round((time.monotonic() - self.start) / 60, 2), "phase": phase,
               "used_mb": round(data["used"], 1), "swap_mb": round(data["swap"], 1), "open_files": data["fds"],
               "threads": data["threads"], "windows": len(self.windows()), "journal_errors": data["journal_errors"]}
        for name, p in sorted(data["procs"].items()):
            row[f"pss_{name}"] = round(p["pss"], 2)
            row[f"fd_{name}"] = p["fd"]
            row[f"threads_{name}"] = p["threads"]
        self.rows.append(row)
        self.check_crashes()
        self.write_csv()
        if len(self.rows) % 4 == 1:
            self.shot(f"sample-{len(self.rows):03d}")

    def write_csv(self):
        keys = []
        for r in self.rows:
            keys += [k for k in r if k not in keys]
        with open(os.path.join(OUT, "samples.csv"), "w") as f:
            f.write(",".join(keys) + "\n")
            f.writelines(",".join(str(r.get(k, "")) for k in keys) + "\n" for r in self.rows)

    def growth(self):
        rows = [r for r in self.rows if r["phase"] == "use"]
        if rows:
            # The first fifth, at most 45 minutes, loads fonts and fills caches.
            first = rows[0]["minutes"]
            warm = min(45, (rows[-1]["minutes"] - first) / 5)
            rows = [r for r in rows if r["minutes"] >= first + warm]
        result = {}
        for key in sorted({k for r in rows for k in r}):
            kind = "used" if key == "used_mb" else "fd" if key == "open_files" or key.startswith("fd_") else \
                "threads" if key.startswith("threads") else "pss" if key.startswith("pss_") else None
            if kind:
                result[key] = judge([(r["minutes"] / 60, r[key]) for r in rows if key in r],
                                    LIMITS[kind] * (4 if key == "open_files" else 8 if key == "threads" else 1))
        return result

    # -- low memory and a full disk ----------------------------------------
    def low_memory(self):
        self.log("phase: little memory")
        self.close_all()
        for program in ("nexus-files", "nexus-calc"):
            self.open(program)
        for name, text in (("ballast", BALLAST), ("hog", HOG)):
            self.put(f"/usr/local/share/nx-{name}.py", text, "root")
        self.sh("rm -f /tmp/nx-hog-stop /tmp/nx-hog-count")
        # From the shell's search, so that it counts as an app of the person.
        before = len(self.windows())
        self.vm.key("meta_l", "s")
        time.sleep(1.5)
        self.vm.type("terminal")
        time.sleep(1.5)
        self.vm.key("ret")
        if not self.until(lambda: len(self.windows()) > before, 30, 1):
            self.trouble("low memory: no terminal from search")
            return
        time.sleep(3)
        ids = {w["id"] for w in self.windows()}
        _, out = self.sh("awk '/^MemTotal/{t=$2} /^MemAvailable/{a=$2} END{print int(t/1024), int(a/1024)}' /proc/meminfo")
        total, available = map(int, out.split())
        ballast = max(100, min(int(total * 0.4), available - 500))
        self.sh(f"systemd-run --quiet --collect --unit=nx-ballast python3 -I /usr/local/share/nx-ballast.py {ballast}")
        time.sleep(8)
        self.vm.type("python3 -I /usr/local/share/nx-hog.py\n")
        state = lambda: self.sh("p=$(pgrep -f '^python3 -I /usr/local/share/nx-hog' | head -1); "
                                "[ -n \"$p\" ] && awk '/^State:/{print $2}' /proc/$p/status; "
                                "cat /proc/$p/oom_score_adj 2>/dev/null")[1].split()
        warned, paused, began = False, False, time.monotonic()
        while time.monotonic() - began < 240:
            now = state()
            if now[:1] == ["T"]:
                paused = True
                break
            if not now and time.monotonic() - began > 20:
                break
            if not warned and self.sh("awk '/^MemTotal/{t=$2} /^MemAvailable/{a=$2} END{exit !(a*5<t)}' /proc/meminfo")[0] == 0:
                time.sleep(3)
                words = self.read_screen("low-warning")
                warned = words is None or "memory" in words
            time.sleep(1)
        self.log(f"low memory: paused={paused} after {time.monotonic() - began:.0f} s, ballast {ballast} MB, state {state()}")
        if not paused:
            self.fail("low memory: the filling program was not paused", state())
        else:
            if not warned:
                self.trouble("low memory: no warning was seen before the pause")
            time.sleep(5)
            words = self.read_screen("low-paused")
            if words is not None and "memory" not in words:
                self.fail("low memory: no notice on the screen", words[-200:])
            missing = ids - {w["id"] for w in self.windows()}
            if missing:
                self.fail("low memory: a window was closed", missing)
            picture = self.vm.screen()[2]
            self.vm.key("meta_l")
            time.sleep(3)
            if differ(self.vm.screen()[2], picture) < 0.03:
                self.fail("low memory: the desktop does not answer the Start key")
            self.shot("low-start")
            self.vm.key("esc")
            self.count("low memory pauses")
        self.sh("touch /tmp/nx-hog-stop; chmod 644 /tmp/nx-hog-stop; systemctl stop nx-ballast", 90)
        if paused:
            count = lambda: self.sh("cat /tmp/nx-hog-count")[1].strip()
            was = count()
            if not self.until(lambda: state()[:1] not in ([], ["T"]) and count() != was, 90, 2):
                self.fail("low memory: the paused program does not go on after memory is free", state())
        self.sh("pkill -CONT -f nx-hog.py; pkill -f nx-hog.py; true")
        self.close_all()
        self.check_crashes()

    def full_disk(self):
        self.log("phase: full disk")
        self.close_all()
        d = f"/home/{USER}/nx-long"
        line = "a line of the notes that must not be lost.\n"
        self.put(f"{d}/notes.txt", (line * 200)[:8192])
        total = lambda: self.sh(f"sha256sum {d}/notes.txt")[1].split()[:1]
        before = total()
        if not self.open(f"nexus-edit {d}/notes.txt", maximize=True):
            self.fail("nexus-edit does not open")
            return
        self.vm.key("ctrl", "end")
        self.vm.type("\nadded while the disk was full\n")
        time.sleep(1)
        # As the person, so that the blocks kept for root stay.
        self.sh(f"runuser -u {USER} -- sh -c 'a=$(df -B1 --output=avail {d} | tail -1); "
                f"fallocate -l $((a - 8388608)) {d}/fill; dd if=/dev/zero of={d}/fill2 bs=1M 2>/dev/null; "
                f"dd if=/dev/zero of={d}/fill3 bs=4k 2>/dev/null; sync'", 300)
        _, free = self.sh(f"df -B1 --output=avail {d} | tail -1")
        self.log(f"full disk: {free.strip()} bytes free for the person")
        if int(free.strip() or 1) > 65536:
            self.trouble("full disk: could not fill it", free)
        before_save = self.vm.screen()[2]
        self.vm.key("ctrl", "s")
        time.sleep(6)
        words = self.read_screen("full-save")
        if not self.running("nexus-edit"):
            self.fail("full disk: the editor ended when saving")
        after = total()
        if after != before:
            _, tail = self.sh(f"tail -c 40 {d}/notes.txt")
            if "disk was full" not in tail:
                self.fail("full disk: the file is damaged", self.sh(f"stat -c %s {d}/notes.txt")[1])
            else:
                self.trouble("full disk: the save still found room")
        else:
            changed = differ(self.vm.screen()[2], before_save) > 0.02
            self.log(f"full disk: old file whole; screen changed={changed}; "
                     f"message read={None if words is None else 'full' in words}")
            if not changed or (words is not None and "full" not in words and "not saved" not in words):
                self.fail("full disk: no plain message", (words or "")[-300:])
            self.count("saves refused on a full disk")
        # Locking must work with no room as well.
        self.vm.key("esc")
        self.vm.key("meta_l", "l")
        if not self.until(lambda: self.running("nexus-lock"), 15) or not self.lock_screen():
            self.fail("full disk: does not lock")
        else:
            time.sleep(2)
            self.vm.type(PASSWORD + "\n")
            if not self.until(lambda: not self.running("nexus-lock"), 30, 1):
                self.fail("full disk: does not unlock")
        self.sh(f"rm -f {d}/fill {d}/fill2 {d}/fill3; sync")
        time.sleep(3)
        self.vm.key("esc")
        time.sleep(1)
        self.vm.key("ctrl", "s")
        if not self.until(lambda: "disk was full" in self.sh(f"tail -c 40 {d}/notes.txt")[1], 15, 1):
            self.fail("full disk: the text cannot be saved after room is made")
        self.close_all()
        self.check_crashes()

    # -- the run -----------------------------------------------------------
    def setup(self):
        s = Scenario("install")
        disk = qcow2(s.path("disk.qcow2"), "32G")
        vars_file = s.path("vars.fd")
        with Guest(OUT, "installer", "uefi", [disk], vars_file=vars_file, iso=os.environ["NEXUS_ISO"], gpu="VGA") as vm:
            vm.ready(300)
            vm.sh("systemctl is-system-running --wait; udevadm settle", 180)
            install(s, vm, answers())
            vm.sh("systemd-run --on-active=2 systemctl poweroff")
            vm.proc.wait(180)
        self.log("installed")
        self.vm = Guest(OUT, "installed", "uefi", [disk], vars_file=vars_file, gpu="VGA")
        self.vm.ready(300)
        self.vm.sh("systemctl is-system-running --wait", 200)
        if not self.vm.wait_screen(login_screen, 120):
            raise Lost("no login screen")
        time.sleep(3)
        self.vm.type(PASSWORD + "\n")
        if not self.until(lambda: self.running("nexus-shell"), 90, 2):
            self.shot("no-desktop")
            raise Lost("signing in does not open the desktop")
        time.sleep(15)
        # No locking or dark screen by idle time: the test locks itself.
        self.put(f"/home/{USER}/.config/nexus/settings.toml",
                 "[power]\nlock_after_s = 0\ndim_after_s = 0\nscreen_off_after_s = 0\n")
        self.sh(f"chown -R {USER}: /home/{USER}/.config")
        self.msg("reload-config")
        self.put("/root/nx-sample.py", SAMPLE, "root")
        self.shot("desktop")
        self.check_crashes()

    def use(self, until, every):
        weighted = [(self.a_app, 40), (self.a_window, 12), (self.a_panel, 14), (self.a_workspace, 5),
                    (self.a_files, 6), (self.a_settings, 7), (self.a_lock, 9), (self.a_sleep, 7)]
        actions, weights = zip(*weighted)
        # Each kind once first, so that a short run tries all of them.
        first = list(actions)
        self.rng.shuffle(first)
        next_sample = time.monotonic()
        while time.monotonic() < until or first:
            if time.monotonic() >= next_sample:
                self.step(self.sample)
                next_sample = time.monotonic() + every
            self.step(first.pop() if first else self.rng.choices(actions, weights)[0])
            if time.monotonic() - self.said >= 600:
                self.said = time.monotonic()
                self.log(f"progress: {self.counts}; failures {list(self.failures)}; troubles "
                         f"{sum(e['times'] for e in self.soft.values())}; "
                         f"used {self.rows[-1]['used_mb'] if self.rows else '?'} MB")
                self.write_result(False)
            if time.monotonic() > self.end - 120:
                break
        self.step(self.sample)

    def step(self, action):
        try:
            action()
        except Lost:
            raise
        except Exception as e:  # noqa: BLE001 - one bad step must not end the run
            self.trouble(action.__name__, "".join(traceback.format_exception(e))[-400:])
            if self.vm.proc.poll() is not None:
                raise Lost(f"QEMU ended: {e}")
            try:
                self.vm.sh("true", 60)
            except (TimeoutError, ConnectionError, OSError) as dead:
                raise Lost(f"the guest does not answer: {dead}")

    def write_result(self, final, complete=False):
        growth = self.growth()
        grows = {k: g for k, g in growth.items() if g["fail"]}
        passed = complete and not self.failures and not grows
        data = {"result": ("PASS" if passed else "FAIL") if final else "RUNNING", "complete": complete,
                "seed": self.seed, "hours": round((time.monotonic() - self.start) / 3600, 2),
                "counts": self.counts, "failures": self.failures, "growth_failures": grows,
                "troubles": self.soft, "apps_opened": sorted(self.opened), "samples": len(self.rows), "growth": growth}
        with open(os.path.join(OUT, "result.json"), "w") as f:
            json.dump(data, f, indent=1, default=str)
        lines = [f"{data['result']}  seed {self.seed}, {data['hours']} h, {len(self.rows)} samples, "
                 f"{'ran to its end' if complete else 'NOT run to its end'}", "", "Done:"]
        lines += [f"  {v:6d} {k}" for k, v in sorted(self.counts.items())]
        lines += ["", "Failures:"] + [f"  {k} (x{v['times']}, first at {v['first_min']} min): {v['detail'][-300:]}"
                                      for k, v in self.failures.items()]
        lines += [f"  {k} keeps growing: {g['slope']} per hour, {g['rise']} in all" for k, g in grows.items()]
        lines += ["", "Test steps that did not work:"] + [f"  {k} (x{v['times']}): {v['detail'][-200:]}"
                                                         for k, v in self.soft.items()]
        lines += ["", "Growth after warm-up (per hour; MB for used_mb and pss_*):"]
        lines += [f"  {k:42s} {g['slope']:9.2f}  rise {g['rise']:8.2f}  z {g['z']:5.1f}  "
                  f"{'FAIL' if g['fail'] else 'ok' if g['judged'] else 'not judged (too short)'}"
                  for k, g in growth.items() if not k.startswith("threads_")]
        with open(os.path.join(OUT, "result.txt"), "w") as f:
            f.write("\n".join(lines) + "\n")
        if final:
            print("\n".join(lines), flush=True)
        return passed

    def main(self):
        shutil.rmtree(OUT, ignore_errors=True)
        shutil.rmtree(WORK, ignore_errors=True)
        os.makedirs(OUT)
        self.log(f"seed {self.seed}, {ARGS.hours} h")
        complete = False

        def stop(*_):
            raise Lost("stopped from outside")
        signal.signal(signal.SIGTERM, stop)
        signal.signal(signal.SIGINT, stop)
        try:
            self.setup()
            left = self.end - time.monotonic()
            # Time kept for little memory, the full disk and the end.
            reserve = min(900, max(420, left * 0.1))
            every = min(480, max(90, (left - reserve) / 30))
            self.use(time.monotonic() + max(120, left - reserve), every)
            for phase in (self.low_memory, self.full_disk):
                self.step(phase)
            for action in (self.a_app, self.a_sleep, self.a_lock):
                self.step(action)
            self.step(lambda: self.sample("after"))
            complete = True
        except (Exception, SystemExit) as e:  # noqa: BLE001 - the result is always written
            self.fail("the run ended early", "".join(traceback.format_exception(e))[-800:])
        finally:
            passed = self.write_result(True, complete)
            if self.vm:
                try:
                    _, journal = self.vm.sh("journalctl -b -p 4 -q --no-pager | tail -1500", 60)
                    with open(os.path.join(OUT, "journal.log"), "w") as f:
                        f.write(journal + "\n")
                except Exception as e:  # noqa: BLE001
                    self.log(f"no journal: {e}")
                self.vm.kill()
            shutil.rmtree(WORK, ignore_errors=True)
        return 0 if passed else 1


sys.exit(Run().main())
