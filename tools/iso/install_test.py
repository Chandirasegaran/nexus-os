"""Installer scenarios in QEMU. Started by test-install.sh.

Every scenario uses its own disk images under build/vm/install, so any two can
run at the same time. Only files are ever given to QEMU, never host disks.
"""
import contextlib, fcntl, glob, json, os, re, shutil, subprocess, sys, time

from vmlib import VM, qcow2, untouched, passphrase_prompt, login_screen, OVMF

HERE = os.path.dirname(os.path.abspath(__file__))
BASE = os.path.realpath(os.environ.get("NEXUS_VM_DIR", os.path.join(HERE, "../../../build/vm")) + "/install")
ISO = os.environ.get("NEXUS_ISO") or max(
    glob.glob(os.path.join(HERE, "../../../build/iso*/nexusos-*.iso")), key=os.path.getmtime)
# Set to try a new installer build without rebuilding the ISO.
BIN = os.environ.get("NEXUS_TEST_BIN")

# Test values for throw-away virtual machines.
USER, PASSWORD, PASSPHRASE = "tester", "nx-test-password", "nx test passphrase"
ESP_TYPE = "C12A7328-F81F-11D2-BA4B-00A0C93EC93B"


class Scenario:
    def __init__(self, name):
        self.name = name
        self.dir = os.path.join(BASE, name)
        shutil.rmtree(self.dir, ignore_errors=True)
        os.makedirs(self.dir)
        self.results = []
        self.start = time.monotonic()

    def path(self, name):
        return os.path.join(self.dir, name)

    def check(self, what, ok, detail=""):
        self.results.append(bool(ok))
        line = f"  [{'ok' if ok else 'FAIL'}] {what}" + (f": {detail}" if detail else "")
        print(f"{self.name}{line}", flush=True)

    def note(self, text):
        print(f"{self.name}  {text}  (+{time.monotonic() - self.start:.0f} s)", flush=True)

    def finish(self):
        ok = bool(self.results) and all(self.results)
        print(f"{'PASS' if ok else 'FAIL'} {self.name}  {sum(self.results)}/{len(self.results)} checks,"
              f" {time.monotonic() - self.start:.0f} s, screens and logs in {self.dir}")
        if ok and not os.environ.get("NEXUS_KEEP"):
            for image in glob.glob(self.path("*.qcow2")):
                os.unlink(image)
        return ok


def payload(dirname):
    """Files the guest reads over 9p: the fake Windows loader, a newer installer."""
    os.makedirs(dirname, exist_ok=True)
    loader = os.path.join(BASE, "bootmgfw.efi")
    with lock("loader"):
        if not os.path.exists(loader):
            cfg = os.path.join(BASE, "fakewin.cfg")
            with open(cfg, "w") as f:
                f.write('echo "FAKE_WINDOWS_BOOTED"\nsleep 600\n')
            subprocess.run(["docker", "run", "--rm", "-v", f"{BASE}:/w", "nexusos-iso-builder",
                            "grub-mkstandalone", "-O", "x86_64-efi", "-o", "/w/bootmgfw.efi",
                            "--modules=echo sleep normal", "--locales=", "--fonts=", "--themes=",
                            "boot/grub/grub.cfg=/w/fakewin.cfg"], check=True)
    shutil.copy(loader, dirname)
    if BIN:
        shutil.copy(BIN, os.path.join(dirname, "nexus-installer"))
    return dirname


@contextlib.contextmanager
def lock(name):
    os.makedirs(BASE, exist_ok=True)
    with open(os.path.join(BASE, f".{name}.lock"), "w") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        yield


MOUNT_PAYLOAD = """mkdir -p /run/nxp
mountpoint -q /run/nxp || { modprobe 9pnet_virtio; mount -t 9p -o trans=virtio,version=9p2000.L,ro nxp /run/nxp; }
[ -e /run/nxp/nexus-installer ] && ln -sf /run/nxp/nexus-installer /usr/local/sbin/nexus-installer
true"""


def live(s, name, firmware, disks, **kw):
    """Boots the live ISO with the disks attached."""
    kw.setdefault("payload", payload(s.path("payload")))
    vm = VM(s.dir, name, firmware, disks, iso=None if kw.get("usb_iso") else ISO, **kw)
    try:
        vm.ready()
        vm.sh("systemctl is-system-running --wait; udevadm settle", 120)
        vm.sh(MOUNT_PAYLOAD, check=True)
    except BaseException:
        vm.kill()
        raise
    return vm


def answers(**changes):
    a = {"mode": "erase-disk", "disk": "/dev/vda", "full_name": "Test Person", "username": USER,
         "hostname": "nexustest", "locale": "en_GB.UTF-8", "keyboard": {"layout": "us"},
         "timezone": "Asia/Kolkata"}
    a.update(changes)
    return a


def installer(vm, a, plan="/run/plan.json"):
    """Runs `plan`. Returns (status, parsed reply)."""
    vm.sh(f"cat > /run/answers.json <<'JSON'\n{json.dumps(a)}\nJSON", check=True)
    status, out = vm.sh(f"PATH=/usr/local/sbin:$PATH nexus-installer plan --answers /run/answers.json > {plan}; "
                        f"s=$?; cat {plan}; exit $s", 120)
    lines = [l for l in out.splitlines() if l.startswith("{")]
    return status, json.loads(lines[-1]) if lines else {"raw": out}


def apply_command(token, encrypt=False, plan="/run/plan.json"):
    secrets = {"password": PASSWORD, **({"passphrase": PASSPHRASE} if encrypt else {})}
    return (f"printf '%s' '{json.dumps(secrets)}' | PATH=/usr/local/sbin:$PATH "
            f"nexus-installer apply --plan {plan} --confirm {token}")


def install(s, vm, a):
    status, plan = installer(vm, a)
    if status != 0:
        s.check("plan accepted", False, json.dumps(plan))
        raise RuntimeError("no plan")
    for change in plan["changes"]:
        s.note("plan: " + change)
    events = []

    def event(line):
        if line.startswith("{"):
            e = json.loads(line)
            events.append(e)
            if e.get("event") != "progress" or e["step"] != "copy" or e["percent"] % 10 == 0:
                s.note(line)

    began = time.monotonic()
    status, out = vm.sh(apply_command(plan["token"], a.get("encrypt", False)), 900, each=event)
    done = status == 0 and events and events[-1].get("event") == "done"
    s.check("installed", done, f"{time.monotonic() - began:.0f} s" if done else out[-600:])
    if not done:
        vm.sh("tail -60 /var/log/nexus-installer.log")
        raise RuntimeError("install failed")
    percents = [e["percent"] for e in events if e.get("event") == "progress"]
    s.check("progress only goes forward", percents == sorted(percents) and percents[-1] == 100)
    _, left = vm.sh("findmnt -rn | grep -c nexus-installer; ls /dev/mapper; "
                    f"grep -c -e '{PASSWORD}' -e '{PASSPHRASE}' /var/log/nexus-installer.log")
    lines = left.split()
    s.check("no mounts or open volumes left", lines[0] == "0" and "nexus-root" not in lines)
    s.check("no password in the log", lines[-1] == "0")
    return plan


def unlock(s, vm, shot):
    seen = vm.wait_screen(passphrase_prompt, 90)
    s.check("passphrase prompt on the splash", seen, vm.shot(shot))
    if seen:
        vm.type(PASSPHRASE)
        time.sleep(0.5)
        vm.shot(shot + "-typed")
        vm.key("ret")


def boot_installed(s, firmware, disk, vars_file, encrypt=False, name="installed"):
    """Boots from the disk alone, logs in on the screen, checks the system."""
    began = time.monotonic()
    with VM(s.dir, name, firmware, [disk], vars_file=vars_file) as vm:
        if encrypt:
            unlock(s, vm, f"{name}-passphrase")
        vm.ready()
        _, state = vm.sh("systemctl is-system-running --wait", 150)
        s.note(f"booted from the disk in {time.monotonic() - began:.0f} s, state {state}")
        # One account, so it is already chosen: only the password is asked.
        seen = vm.wait_screen(login_screen, 60)
        s.check("the login screen, not a text prompt", seen, vm.shot(f"{name}-login"))
        vm.type("not the password\n")
        time.sleep(4)
        _, who = vm.sh(f"pgrep -u {USER} -x nexus-comp >/dev/null && echo in || echo out")
        s.check("a wrong password is refused", who.strip() == "out" and vm.wait_screen(login_screen, 20),
                vm.shot(f"{name}-wrong"))
        vm.type("\n")
        time.sleep(1)
        vm.type(PASSWORD + "\n")
        # The desktop comes up as the new user; a terminal on it runs zsh.
        user = f"runuser -u {USER} --"
        code, out = vm.sh(f"""
for i in $(seq 30); do
  uid=$(id -u {USER})
  sock=$(ls /run/user/$uid/wayland-* 2>/dev/null | grep -v lock | head -1)
  [ -n "$sock" ] && pgrep -u {USER} -x nexus-comp >/dev/null && pgrep -u {USER} -x nexus-shell >/dev/null && break
  sleep 1
done
pgrep -u {USER} -l nexus-
[ -n "$sock" ] || exit 1
cd /home/{USER}
{user} env HOME=/home/{USER} SHELL=/usr/bin/zsh XDG_RUNTIME_DIR=/run/user/$uid WAYLAND_DISPLAY=${{sock##*/}} setsid nexus-terminal >/dev/null 2>&1 &
# Keys typed before the window is open go nowhere.
for i in $(seq 40); do
  term=$(pgrep -u {USER} -x nexus-terminal | head -1) && pgrep -P "$term" -x zsh >/dev/null && break
  sleep 0.5
done
sleep 3""", 90)
        s.check("login on the screen opens the desktop", code == 0 and "nexus-comp" in out and "nexus-shell" in out,
                out.replace("\n", " | "))
        vm.type('echo "who=$USER zsh=$ZSH_VERSION" > /tmp/nx-who\n')
        time.sleep(1.5)
        vm.shot(f"{name}-session")
        _, out = vm.sh("cat /tmp/nx-who; loginctl --no-legend list-sessions")
        if encrypt:
            # Kernel updates must also work with /boot on its own file system.
            code, out2 = vm.sh("""k=$(uname -r); rm -f /boot/vmlinuz-$k
dpkg-reconfigure linux-image-$k 2>&1 && test -s /boot/vmlinuz-$k && test -s /boot/initrd.img-$k""", 150)
            s.check("setting up the kernel again works with a separate /boot", code == 0,
                    out2[-400:].replace("\n", " | "))
        s.check("the terminal runs zsh as the new user",
                re.search(rf"who={USER} zsh=5\.", out), out.replace("\n", " | "))
        checks = f"""
echo "failed=$(systemctl --failed --no-legend --plain | wc -l)"; systemctl --failed --no-legend --plain
timedatectl | grep 'RTC in local TZ' | sed 's/^ */rtc: /'
echo "tz=$(timedatectl show -p Timezone --value) lang=$(. /etc/default/locale; echo $LANG) host=$(hostname)"
echo "shell=$(getent passwd {USER} | cut -d: -f7)"
getent passwd live >/dev/null && echo live=present || echo live=absent
grep -rs NOPASSWD /etc/sudoers /etc/sudoers.d && echo nopasswd=present || echo nopasswd=absent
echo "root=$(passwd -S root | cut -d' ' -f2)"
runuser -u {USER} -- sudo -n true >/dev/null 2>&1 && echo sudo-n=allowed || echo sudo-n=refused
echo "sudo-pw=$(echo '{PASSWORD}' | runuser -u {USER} -- sudo -S -p '' id -u)"
echo "groups=$(id -nG {USER} | tr ' ' ,)"
dpkg-query -W -f='${{db:Status-Status}}' live-boot 2>/dev/null | grep -q installed && echo liveboot=present || echo liveboot=absent
ls /usr/libexec/nexus/live-setup /usr/libexec/nexus/boot-report /etc/systemd/system/nexus-live-setup.service 2>/dev/null | wc -l | sed 's/^/livefiles=/'
echo "cmdline=$(cat /proc/cmdline)"
echo "machineid=$(wc -c </etc/machine-id)"
findmnt --verify --tab-file /etc/fstab >/dev/null 2>&1 && echo fstab=verified || findmnt --verify
grep -v ^UUID /etc/fstab; echo "uuid-lines=$(grep -c ^UUID= /etc/fstab)"
echo "root-src=$(findmnt -no SOURCE,FSTYPE / | tr -s ' ' ,)"
echo "swap=$(swapon --show=NAME --noheadings)"
findmnt -no SOURCE /boot /boot/efi | sed 's/^/mounted=/'
echo "secureboot=$(mokutil --sb-state 2>&1 | head -1)"
efibootmgr 2>/dev/null | grep -E '^Boot(Order|[0-9A-F]{{4}})' | cut -f1
grep -E '^menuentry|^submenu' /boot/grub/grub.cfg | cut -d"'" -f2 | sed 's/^/grub=/'
"""
        _, out = vm.sh(checks, 90)
        for line in out.splitlines():
            s.note("| " + line)
        has = lambda text: text in out.splitlines()
        s.check("0 failed units", has("failed=0"))
        s.check("hardware clock in local time", has("rtc: RTC in local TZ: yes"))
        s.check("time zone, language, name", has("tz=Asia/Kolkata lang=en_GB.UTF-8 host=nexustest"))
        s.check("user's shell is zsh", has("shell=/usr/bin/zsh"))
        s.check("no live user, files or packages", has("live=absent") and has("liveboot=absent")
                and has("livefiles=0") and "boot=live" not in out)
        s.check("no NOPASSWD rule", has("nopasswd=absent"))
        s.check("root locked", has("root=L"))
        s.check("sudo needs the password", has("sudo-n=refused") and has("sudo-pw=0"))
        s.check("fstab verified, by UUID", has("fstab=verified") and has("/swapfile none swap sw 0 0")
                and has("swap=/swapfile") and not re.search(r"^/dev/", out, re.M))
        # A start-up file made on this computer, as after a kernel update.
        _, out2 = vm.sh("""update-initramfs -u >/dev/null 2>&1; echo "update=$?"
k=$(uname -r); echo "initrd=$(stat -c %s /boot/initrd.img-$k)"
lsinitramfs /boot/initrd.img-$k | grep -E '/(drivers/(gpu|net/wireless|bluetooth|media)|sound|firmware/(amdgpu|i915|xe|nvidia|radeon|iwlwifi|intel/sof|ath|rtw|brcm))' | head -5""", 200)
        size = re.search(r"initrd=(\d+)", out2)
        s.note("| " + out2.replace("\n", " | "))
        s.check("the start-up file stays small after an update", "update=0" in out2 and size
                and int(size[1]) < 60_000_000, f"{int(size[1]) / 1e6:.1f} MB" if size else out2[-300:])
        s.check("no graphics, wireless or sound drivers in it", not re.search(r"(drivers|firmware)/", out2))
        if encrypt:
            s.check("root is on the encrypted volume", has("root-src=/dev/mapper/nexus-root,ext4"))
        if firmware == "secureboot":
            s.check("Secure Boot enabled", has("secureboot=SecureBoot enabled"))
        vm.sh("systemctl poweroff")
        with contextlib.suppress(subprocess.TimeoutExpired):
            vm.proc.wait(30)
    return out


def fresh_install(name, firmware, size="40G", **changes):
    s = Scenario(name)
    disk = qcow2(s.path("disk.qcow2"), size)
    vars_file = s.path("vars.fd")
    a = answers(**changes)
    with live(s, "live", firmware, [disk], vars_file=vars_file) as vm:
        _, out = vm.sh("nexus-installer probe 2>/dev/null || /usr/local/sbin/nexus-installer probe")
        facts = json.loads(out.splitlines()[-1])
        s.note(f"probe: firmware={facts['firmware']} secure_boot={facts['secure_boot']} disks="
               + ",".join(d["path"] for d in facts["disks"]))
        s.check("probe sees the firmware", facts["firmware"] == ("bios" if firmware == "bios" else "uefi")
                and facts["secure_boot"] == (firmware == "secureboot"))
        install(s, vm, a)
    boot_installed(s, firmware, disk, vars_file, encrypt=a.get("encrypt", False))
    return s.finish()


def keeps_data(mode):
    """use-free-space and manual: what was not chosen stays byte for byte."""
    s = Scenario(mode)
    disk = qcow2(s.path("disk.qcow2"), "48G")
    vars_file = s.path("vars.fd")
    third = "size=30GiB, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4" if mode == "manual" else ""
    prepare = f"""set -e
printf 'label: gpt\\nsize=300MiB, type={ESP_TYPE}\\nsize=4GiB, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4\\n{third}\\n' | sfdisk -q /dev/vda
udevadm settle
mkfs.vfat -F 32 /dev/vda1 >/dev/null
mkfs.ext4 -q /dev/vda2
mkdir -p /run/w
mount /dev/vda1 /run/w; mkdir -p /run/w/EFI/keep; echo keep-me > /run/w/EFI/keep/me.txt; umount /run/w
mount /dev/vda2 /run/w; dd if=/dev/urandom of=/run/w/data.bin bs=1M count=64 status=none; umount /run/w
sync
"""
    state = ("sha256sum /dev/vda2; sfdisk --dump /dev/vda | grep -E '^/dev/vda[12] '; "
             "mkdir -p /run/w; mount -o ro /dev/vda1 /run/w; sha256sum /run/w/EFI/keep/me.txt; umount /run/w")
    extra = {"manual": {"root": "/dev/vda3", "esp": "/dev/vda1"}} if mode == "manual" else {}
    with live(s, "live", "uefi", [disk], vars_file=vars_file) as vm:
        vm.sh(prepare, check=True)
        _, before = vm.sh(state, check=True)
        install(s, vm, answers(mode=mode, **extra))
        _, after = vm.sh(state, check=True)
        s.check("the other partition, its entry and the ESP's files are unchanged", before == after,
                "" if before == after else f"{before} != {after}")
    boot_installed(s, "uefi", disk, vars_file)
    return s.finish()


# --- the fake Windows -------------------------------------------------------

BUILD_WINDOWS = rf"""set -e
sfdisk -q /dev/vda <<'T'
label: gpt
size=260MiB, type={ESP_TYPE}, name="EFI system partition"
size=16MiB, type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE, name="Microsoft reserved partition"
size=54GiB, type=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7, name="Basic data partition"
size=700MiB, type=DE94BBA4-06D1-4D40-A16A-BFD50179D6AC, name="Recovery", attrs="RequiredPartition GUID:63"
T
udevadm settle
mkfs.vfat -F 32 -n SYSTEM /dev/vda1 >/dev/null
dd if=/dev/urandom of=/dev/vda2 bs=1M count=16 status=none
mkfs.ntfs -Q -q -L Windows /dev/vda3
mkfs.ntfs -Q -q -L Recovery /dev/vda4
mkdir -p /run/w
mount -t vfat /dev/vda1 /run/w
mkdir -p /run/w/EFI/Microsoft/Boot /run/w/EFI/Boot
cp /run/nxp/bootmgfw.efi /run/w/EFI/Microsoft/Boot/bootmgfw.efi
cp /run/nxp/bootmgfw.efi /run/w/EFI/Boot/bootx64.efi
# os-prober recognises Windows by the loader together with its BCD store.
head -c 16384 /dev/urandom > /run/w/EFI/Microsoft/Boot/BCD
umount /run/w
mount -t ntfs-3g /dev/vda4 /run/w
dd if=/dev/urandom of=/run/w/winre.wim bs=1M count=64 status=none
umount /run/w
mount -t ntfs-3g /dev/vda3 /run/w
mkdir -p /run/w/Windows/System32 /run/w/Users/asha/Documents
for i in 1 2 3 4 5 6; do dd if=/dev/urandom of=/run/w/Users/asha/Documents/file$i.bin bs=1M count=40 status=none; done
for i in $(seq 200); do head -c 5000 /dev/urandom > /run/w/Windows/System32/small$i.dll; done
# Fill the volume with 1 GiB files of zeros (the image stays sparse). The one
# lying furthest from the start becomes the test file: overwritten in place, it
# keeps its clusters.
umount /run/w
mount -t ntfs-3g -o big_writes /dev/vda3 /run/w
i=0
while dd if=/dev/zero of=/run/w/fill$i bs=4M count=256 status=none 2>/dev/null; do i=$((i+1)); done
umount /run/w
furthest=$(for f in $(seq 0 $((i-1))); do
  last=$(ntfsinfo -F /fill$f -v /dev/vda3 | awk '$2 ~ /^0x/ {{print $2}}' | while read x; do echo $((x)); done | sort -n | tail -1)
  echo "$last $f"
done | sort -n | tail -1 | cut -d' ' -f2)
mount -t ntfs-3g /dev/vda3 /run/w
mv /run/w/fill$furthest /run/w/Users/asha/near-the-end.bin
dd if=/dev/urandom of=/run/w/Users/asha/near-the-end.bin bs=1M count=300 conv=notrunc,fsync status=none
truncate -s 300M /run/w/Users/asha/near-the-end.bin
rm /run/w/fill*
sync
umount /run/w
ntfsinfo -F /Users/asha/near-the-end.bin -v /dev/vda3 | sed -n '/Runlist:/,/End of/p'
efibootmgr -q -c -d /dev/vda -p 1 -L 'Windows Boot Manager' -l '\EFI\Microsoft\Boot\bootmgfw.efi'
# Disc first, then Windows: the test can start the live system, as a user
# would from the firmware's boot menu.
dvd=$(efibootmgr | sed -n 's/^Boot\([0-9A-F]*\)\*\? UEFI QEMU DVD.*/\1/p')
win=$(efibootmgr | sed -n 's/^Boot\([0-9A-F]*\)\*\? Windows Boot Manager.*/\1/p')
efibootmgr -q -o $dvd,$win
efibootmgr
"""

SUMS = """set -e
mkdir -p /run/w
mount -t ntfs-3g -o ro /dev/disk/by-partuuid/$(blkid -s PARTUUID -o value /dev/vda3) /run/w
(cd /run/w && find Windows Users -type f -print0 | sort -z | xargs -0 sha256sum) > /run/sums
umount /run/w
echo "ntfs-files $(wc -l </run/sums) $(sha256sum </run/sums | cut -c1-32)"
echo "msr $(sha256sum /dev/vda2 | cut -c1-32)"
rec=$(sfdisk --json /dev/vda | python3 -c 'import json,sys; print(next(p["node"] for p in json.load(sys.stdin)["partitiontable"]["partitions"] if p["type"].startswith("DE94")))')
echo "recovery $(sha256sum $rec | cut -c1-32)"
sfdisk --dump /dev/vda | grep -E "start=" | grep -E "E3C9E316|DE94BBA4" | sed 's/^/entry /'
mount -t vfat -o ro /dev/vda1 /run/w
(cd /run/w/EFI && sha256sum Microsoft/Boot/bootmgfw.efi Microsoft/Boot/BCD Boot/bootx64.efi | cut -c1-32) | sed 's/^/loader /'
umount /run/w
"""


def windows_base(s):
    """Builds the fake Windows disk once. Returns (image, NVRAM, checksums)."""
    image, nvram, sums = (os.path.join(BASE, f"windows.{e}") for e in ("qcow2", "vars", "sums"))
    with lock("windows"):
        if not os.path.exists(sums):
            s.note("building the fake Windows disk")
            qcow2(image, "56G")
            with contextlib.suppress(FileNotFoundError):
                os.unlink(nvram)
            with live(s, "build-windows", "uefi", [image], vars_file=nvram) as vm:
                _, out = vm.sh(BUILD_WINDOWS, 600, check=True)
                s.note(out.replace("\n", "\n    "))
                # The file must lie beyond where Windows will later end (30 GiB).
                runs = re.findall(r"^\s*0x[0-9a-f]+\s+(0x[0-9a-f]+)\s+0x[0-9a-f]+\s*$",
                                  out, re.M)
                cluster = max((int(r, 16) for r in runs), default=0)
                s.check("test file is near the end of the Windows volume",
                        cluster * 4096 > 45 << 30, f"at {cluster * 4096 / (1 << 30):.1f} GiB of 54")
                _, out = vm.sh(SUMS, 300, check=True)
                vm.sh("sync; blockdev --flushbufs /dev/vda", check=True)
            with open(sums, "w") as f:
                f.write(out + "\n")
    with open(sums) as f:
        return image, nvram, f.read().strip()


def windows_copy(s, name="disk"):
    image, nvram, sums = windows_base(s)
    disk = qcow2(s.path(f"{name}.qcow2"), backing=image)
    vars_file = s.path(f"{name}.vars")
    shutil.copy(nvram, vars_file)
    return disk, vars_file, sums


def files_intact(s, disk, sums, label, also=None):
    """Boots the ISO again (with scratch NVRAM) and compares the Windows disk."""
    with live(s, f"verify-{label}", "uefi", [disk], vars_file=s.path(f"verify-{label}.vars")) as vm:
        status, out = vm.sh(SUMS, 300)
        s.check(f"{label}: every Windows file, MSR, recovery and loader unchanged",
                status == 0 and out.strip() == sums, "" if out.strip() == sums else f"\n{out}\nwanted:\n{sums}")
        _, out = vm.sh("ntfsfix --no-action /dev/vda3; echo ntfsfix=$?; ntfsresize --info --force /dev/vda3; echo info=$?", 120)
        s.check(f"{label}: ntfsfix and ntfsresize check the volume clean",
                "ntfsfix=0" in out and "info=0" in out and "ERROR" not in out,
                " | ".join(l for l in out.splitlines() if re.search("ERROR|=|size|successfully|mismatch|accounting failed", l)))
        if also:
            also(vm)


def start_windows(s, disk, vars_file, label):
    """Boots the disk alone and gets to the fake Windows, via GRUB if it is first."""
    vars_copy = s.path(f"start-{label}.vars")
    shutil.copy(vars_file, vars_copy)
    with VM(s.dir, f"start-{label}", "uefi", [disk], vars_file=vars_copy, agent=False) as vm:
        end = time.monotonic() + 60
        via = "the firmware"
        while time.monotonic() < end and "FAKE_WINDOWS_BOOTED" not in vm.log():
            # GRUB draws only on the screen; it waits 5 s when Windows is listed.
            if via == "the firmware" and re.search(r'starting Boot\w+ "NexusOS"', vm.log()):
                time.sleep(2.5)
                vm.shot(f"grub-{label}")
                vm.key("down")
                vm.key("down")
                vm.shot(f"grub-{label}-windows")
                vm.key("ret")
                via = "the NexusOS boot menu"
            time.sleep(0.3)
        booted = "FAKE_WINDOWS_BOOTED" in vm.log()
        vm.shot(f"windows-{label}")
        s.check(f"{label}: Windows starts", booted, f"through {via}")
    return via


def interrupted_resize(s, label):
    """After a cut mid-resize Windows must be told to check the volume."""
    def look(vm):
        _, info = vm.sh("ntfsresize --info /dev/vda3 2>&1 | tail -4", 120)
        status, reply = installer(vm, answers(mode="alongside-windows", size_gib=26))
        flagged = "scheduled for check" in info
        code = reply.get("error", {}).get("code")
        s.note(f"{label}: volume flagged for chkdsk: {flagged}; installer now answers: {code or 'plan accepted'}")
        s.check(f"{label}: a half-resized volume is flagged and the installer will not touch it",
                flagged and code == "dirty")
    return look


def alongside():
    s = Scenario("alongside")
    disk, vars_file, sums = windows_copy(s)
    s.note("fake Windows: " + sums.replace("\n", " ; "))
    with live(s, "live", "uefi", [disk], vars_file=vars_file) as vm:
        _, before = vm.sh("efibootmgr")
        s.check("the Windows boot entry is there before the install", "Windows Boot Manager" in before)
        plan = install(s, vm, answers(mode="alongside-windows", size_gib=26))
        s.check("plan shrinks Windows and keeps the ESP", plan["layout"]["shrink"] is not None
                and plan["layout"]["esp"] == {"Existing": "/dev/vda1"})
        _, order = vm.sh("efibootmgr")
        s.note(order)
    out = boot_installed(s, "uefi", disk, vars_file)
    first = re.search(r"BootOrder: ([0-9A-F]{4})", out)
    s.check("NexusOS first in the boot order, Windows entry kept",
            first and re.search(rf"^Boot{first[1]}\* NexusOS", out, re.M)
            and re.search(r"^Boot[0-9A-F]{4}\* Windows Boot Manager", out, re.M))
    s.check("GRUB lists Windows", re.search(r"^grub=Windows Boot Manager", out, re.M))
    via = start_windows(s, disk, vars_file, "after-install")
    s.check("Windows was started from the GRUB menu", via == "the NexusOS boot menu")
    files_intact(s, disk, sums, "after-install")
    return s.finish()


# (label, progress step to cut at, seconds after it, disk speed limit in bytes/s)
CUTS = [("mid-resize-1", "resize-windows", 2.0, 30_000_000),
        ("mid-resize-2", "resize-windows", 5.0, 30_000_000),
        ("mid-resize-3", "resize-windows", 9.0, 30_000_000),
        ("after-resize", "shrink-partition", 0.0, None),
        ("after-shrink", "partition", 0.4, None),
        ("mid-copy", "copy", 12.0, None),
        ("mid-bootloader", "bootloader", 1.5, None)]


class Cut(Exception):
    pass


def powercut():
    s = Scenario("powercut")
    only = os.environ.get("NEXUS_CUTS")
    for label, step, delay, limit in CUTS:
        if only and label not in only.split(","):
            continue
        disk, vars_file, sums = windows_copy(s, label)
        with live(s, f"live-{label}", "uefi", [disk], vars_file=vars_file, throttle=limit) as vm:
            status, plan = installer(vm, answers(mode="alongside-windows", size_gib=26))
            if status:
                s.check(f"{label}: plan", False, json.dumps(plan))
                continue
            written = "awk '$3 == \"vda\" {print int($10 / 2048)}' /proc/diskstats"
            _, before = vm.sh(written)
            vm.sh(apply_command(plan["token"]) + " > /run/apply.log 2>&1 &\ntrue")
            end = time.monotonic() + 600
            tail = ("touch /run/apply.log; timeout 2 tail -n 40 /run/apply.log; "
                    "tail -n 3 /var/log/nexus-installer.log")
            while time.monotonic() < end:
                _, out = vm.sh(tail)
                if f'"step":"{step}"' in out or '"event":"error"' in out or '"event":"done"' in out:
                    break
                time.sleep(0.2)
            reached = f'"step":"{step}"' in out
            time.sleep(delay)
            _, last = vm.sh("grep '^== ' /var/log/nexus-installer.log | tail -n 1; "
                            "grep '^\\$ ' /var/log/nexus-installer.log | tail -n 1 | cut -c1-120; tail -n 1 /run/apply.log")
            _, after = vm.sh(written)
            vm.kill()
        s.note(f"{label}: {int(after) - int(before)} MiB written to the disk when the power failed")
        s.check(f"{label}: power cut during '{step}'", reached and '"event":"done"' not in last,
                last.replace("\n", " | ")[-260:])
        start_windows(s, disk, vars_file, label)
        files_intact(s, disk, sums, label,
                     interrupted_resize(s, label) if label.startswith("mid-resize") else None)
    return s.finish()


VARIANTS = ["bitlocker", "hibernated", "dirty", "too-full"]

MAKE_VARIANTS = r"""set -e
mkdir -p /run/w
printf -- '-FVE-FS-' | dd of=/dev/vda3 bs=1 seek=3 conv=notrunc,fsync status=none
mount -t ntfs-3g /dev/vdb3 /run/w
{ printf 'hibr'; head -c 8188 /dev/zero; } > /run/w/hiberfil.sys
umount /run/w
# A resize leaves the volume marked for a check, as an unclean Windows does.
echo y | ntfsresize --size 50G /dev/vdc3 >/dev/null
mount -t ntfs-3g /dev/vdd3 /run/w
touch /run/w/big-game.bin
umount /run/w
ntfsfallocate -l $((34*1024*1024*1024)) /dev/vdd3 /big-game.bin
sync
"""


def refusals():
    s = Scenario("refusals")
    base, _, _ = windows_base(s)
    made = [qcow2(s.path(f"{v}.base.qcow2"), backing=base) for v in VARIANTS]
    with live(s, "make", "uefi", made, vars_file=s.path("make.vars")) as vm:
        vm.sh(MAKE_VARIANTS, 300, check=True)
    disks = [qcow2(s.path(f"{v}.qcow2"), backing=m) for v, m in zip(VARIANTS, made)]
    blank = qcow2(s.path("blank.qcow2"), "40G")
    stick = qcow2(s.path("usbstick.qcow2"), backing=os.path.realpath(ISO))
    with live(s, "live", "uefi", disks + [blank], usb_iso=stick, vars_file=s.path("live.vars")) as vm:
        _, out = vm.sh("findmnt -no SOURCE /run/live/medium; lsblk -dno NAME,SIZE,TYPE")
        s.note("live medium and disks: " + out.replace("\n", " | "))
        medium = re.sub(r"\d+$", "", out.splitlines()[0])
        targets = [(v, f"/dev/vd{c}", v) for v, c in zip(VARIANTS, "abcd")]
        targets.append(("live medium", medium, "live-medium"))
        for label, disk, code in targets:
            for mode in ["alongside-windows"] + (["erase-disk"] if code == "live-medium" else []):
                status, reply = installer(vm, answers(mode=mode, disk=disk))
                error = reply.get("error", {})
                s.check(f"{label} refused ({mode})", status == 2 and error.get("code") == code,
                        error.get("message", json.dumps(reply)[:300]))
        status, plan = installer(vm, answers(disk="/dev/vde"))
        s.check("a plan for the blank disk", status == 0)
        _, out = vm.sh(apply_command("0000000000000000"))
        s.check("wrong confirm token refused", '"code":"confirm"' in out, out[-160:])
        vm.sh("echo 'label: gpt\n,1GiB' | sfdisk -q /dev/vde; udevadm settle; sfdisk --dump /dev/vde > /run/changed", check=True)
        _, out = vm.sh(apply_command(plan["token"]) + "; sfdisk --dump /dev/vde | diff - /run/changed && echo table-same")
        s.check("a disk changed after planning is refused", '"code":"changed"' in out and "table-same" in out, out[-200:])
    for label, image in zip(VARIANTS + ["live medium"], disks + [stick]):
        written, same = untouched(image)
        s.check(f"{label}: disk unchanged", written == 0 and same, f"{written} bytes written, qemu-img compare {'identical' if same else 'DIFFERS'}")
    return s.finish()


SCENARIOS = {
    "uefi": lambda: fresh_install("uefi", "uefi"),
    "bios": lambda: fresh_install("bios", "bios"),
    "encrypted": lambda: fresh_install("encrypted", "uefi", encrypt=True),
    "secureboot": lambda: fresh_install("secureboot", "secureboot"),
    "alongside": alongside,
    "freespace": lambda: keeps_data("use-free-space"),
    "manual": lambda: keeps_data("manual"),
    "refusals": refusals,
    "powercut": powercut,
}

if __name__ == "__main__":
    os.makedirs(BASE, exist_ok=True)
    print(f"ISO {ISO}" + (f", installer from {BIN}" if BIN else ""))
    try:
        ok = SCENARIOS[sys.argv[1]]()
    except Exception as e:
        print(f"FAIL {sys.argv[1]}: {type(e).__name__}: {e}")
        ok = False
    sys.exit(0 if ok else 1)
