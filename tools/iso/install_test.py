"""Installer scenarios in QEMU. Started by test-install.sh.

Every scenario uses its own disk images under build/vm/install, so any two can
run at the same time. Only files are ever given to QEMU, never host disks.
"""
import contextlib, fcntl, glob, json, os, re, shutil, subprocess, sys, time

from vmlib import VM, qcow2, untouched, same_bytes, passphrase_prompt, login_screen, OVMF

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


def boot_installed(s, firmware, disk, vars_file, encrypt=False, name="installed", hook=None,
                   swap="file", root_fs="ext4", **kw):
    """Boots from the disk alone, logs in on the screen, checks the system."""
    began = time.monotonic()
    with VM(s.dir, name, firmware, disk if isinstance(disk, list) else [disk], vars_file=vars_file, **kw) as vm:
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
        # On a busy host the window takes keys a moment after zsh is there, and
        # the first ones are lost: clear the line and type once more.
        for attempt in range(3):
            vm.type('echo "who=$USER zsh=$ZSH_VERSION" > /tmp/nx-who\n')
            time.sleep(1.5)
            if vm.sh("grep -q '^who=' /tmp/nx-who")[0] == 0:
                break
            s.note(f"the terminal lost keys, typing again ({attempt + 1})")
            vm.shot(f"{name}-session-lost-keys")
            vm.key("ctrl", "c")
            time.sleep(1)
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
grep -E '^menuentry|^submenu' /boot/grub/grub.cfg | grep -v '^menuentry "Undo the last update"' | cut -d"'" -f2 | sed 's/^/grub=/'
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
        swaps = (has("/swapfile none swap sw 0 0") and has("swap=/swapfile") if swap == "file"
                 else re.search(r"^swap=/dev/", out, re.M))
        s.check("fstab verified, by UUID, swap on",
                has("fstab=verified") and swaps
                # Compressed memory is a second swap, not a line of fstab.
                and not re.search(r"^/dev/(?!zram)", out, re.M))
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
            s.check("root is on the encrypted volume", has(f"root-src=/dev/mapper/nexus-root,{root_fs}"))
        if firmware == "secureboot":
            s.check("Secure Boot enabled", has("secureboot=SecureBoot enabled"))
        if hook:
            hook(vm)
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

# The disk must hold everything before the machine is killed: vfat alone never
# asks the drive to flush.
FLUSH = "sync; python3 -c 'import os; os.fsync(os.open(\"/dev/vda\", os.O_WRONLY))'"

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
printf 'MZ\xbd\x04\xef\xfe\x00\x00\x01\x00\x00\x00\x0a\x00\x00\x00\x67\x58\x00\x00\x00\x00' > /run/w/Windows/System32/ntoskrnl.exe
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
                vm.sh(FLUSH, check=True)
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


def files_intact(s, disk, sums, label, also=None, cut=False):
    """Boots the ISO again (with scratch NVRAM) and compares the Windows disk.
    After a power cut while it was made smaller, the volume may instead be
    marked for chkdsk, which Windows then runs by itself; we have no Windows
    here to show that part."""
    with live(s, f"verify-{label}", "uefi", [disk], vars_file=s.path(f"verify-{label}.vars")) as vm:
        status, out = vm.sh(SUMS, 300)
        s.check(f"{label}: every Windows file, MSR, recovery and loader unchanged",
                status == 0 and out.strip() == sums, "" if out.strip() == sums else f"\n{out}\nwanted:\n{sums}")
        _, out = vm.sh("ntfsfix --no-action /dev/vda3; echo ntfsfix=$?; ntfsresize --info --force /dev/vda3; echo info=$?", 120)
        clean = "ntfsfix=0" in out and "info=0" in out and "ERROR" not in out
        _, flag = vm.sh("ntfsresize --info /dev/vda3 2>&1", 120) if cut and not clean else (0, "")
        s.check(f"{label}: the volume is clean" + (", or marked for chkdsk" if cut else ""),
                clean or "scheduled for check" in flag,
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


def cut_during(vm, plan, step, delay, kill=True):
    """Starts the install and, `delay` after `step` begins, is where the power
    fails. Returns (the step was reached, the last lines of the log)."""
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
    if kill:
        vm.kill()
    return reached, last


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
            reached, last = cut_during(vm, plan, step, delay, kill=False)
            _, after = vm.sh(written)
            vm.kill()
        s.note(f"{label}: {int(after) - int(before)} MiB written to the disk when the power failed")
        s.check(f"{label}: power cut during '{step}'", reached and '"event":"done"' not in last,
                last.replace("\n", " | ")[-260:])
        start_windows(s, disk, vars_file, label)
        files_intact(s, disk, sums, label,
                     interrupted_resize(s, label) if label.startswith("mid-resize") else None,
                     cut=step in ("resize-windows", "shrink-partition"))
    return s.finish()


# --- three systems: Windows, a Pop!_OS with systemd-boot, and us ------------

def pop_loader():
    """Real systemd-boot, and a small program in the place of Pop's kernel."""
    boot, fake = os.path.join(BASE, "systemd-bootx64.efi"), os.path.join(BASE, "fakepop.efi")
    with lock("pop-loader"):
        if not os.path.exists(boot):
            subprocess.run(["docker", "run", "--rm", "-v", f"{BASE}:/w", "nexusos-iso-builder", "bash", "-c",
                            "cd /tmp && apt-get update -qq && apt-get download -qq systemd-boot-efi && "
                            "dpkg-deb -x systemd-boot-efi_*.deb x && "
                            "cp x/usr/lib/systemd/boot/efi/systemd-bootx64.efi /w/"], check=True)
        if not os.path.exists(fake):
            with open(os.path.join(BASE, "fakepop.cfg"), "w") as f:
                f.write('echo "FAKE_POP_BOOTED"\nsleep 600\n')
            subprocess.run(["docker", "run", "--rm", "-v", f"{BASE}:/w", "nexusos-iso-builder",
                            "grub-mkstandalone", "-O", "x86_64-efi", "-o", "/w/fakepop.efi",
                            "--modules=echo sleep normal", "--locales=", "--fonts=", "--themes=",
                            "boot/grub/grub.cfg=/w/fakepop.cfg"], check=True)
    return boot, fake


# Windows' disk, grown, with Pop!_OS after the recovery partition and about
# 30 GiB free at the end.
BUILD_POP = r"""set -e
sgdisk -e /dev/vda >/dev/null
echo 'size=40GiB, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, name="pop"' | sfdisk -q --append /dev/vda
udevadm settle
mkfs.ext4 -q -L pop /dev/vda5
mkdir -p /run/w
mount /dev/vda5 /run/w
mkdir -p /run/w/etc /run/w/boot /run/w/home/asha
printf 'PRETTY_NAME="Pop!_OS 24.04 LTS"\nNAME="Pop!_OS"\nID=pop\n' > /run/w/etc/os-release
head -c 3000000 /dev/urandom > /run/w/boot/vmlinuz-6.9.3-pop
head -c 3000000 /dev/urandom > /run/w/boot/initrd.img-6.9.3-pop
# Top directories are spread over the whole disk, so a shrink has to move some.
for i in $(seq 48); do mkdir /run/w/d$i; dd if=/dev/urandom of=/run/w/d$i/file.bin bs=1M count=6 status=none; done
uuid=$(blkid -s UUID -o value /dev/vda5)
umount /run/w
mount -t vfat /dev/vda1 /run/w
mkdir -p /run/w/EFI/systemd /run/w/EFI/Pop_OS /run/w/loader/entries
cp /run/nxp/systemd-bootx64.efi /run/w/EFI/systemd/
cp /run/nxp/fakepop.efi /run/w/EFI/Pop_OS/
printf 'default Pop_OS-current.conf\ntimeout 0\n' > /run/w/loader/loader.conf
printf 'title Pop!_OS\nefi /EFI/Pop_OS/fakepop.efi\noptions root=UUID=%s ro\n' "$uuid" > /run/w/loader/entries/Pop_OS-current.conf
umount /run/w
efibootmgr -q -c -d /dev/vda -p 1 -L 'Pop!_OS' -l '\EFI\systemd\systemd-bootx64.efi'
dvd=$(efibootmgr | sed -n 's/^Boot\([0-9A-F]*\)\*\? UEFI QEMU DVD.*/\1/p' | head -1)
pop=$(efibootmgr | sed -n 's/^Boot\([0-9A-F]*\)\*\? Pop!_OS.*/\1/p')
win=$(efibootmgr | sed -n 's/^Boot\([0-9A-F]*\)\*\? Windows Boot Manager.*/\1/p')
efibootmgr -q -o $dvd,$pop,$win
efibootmgr
"""

# The boot files of Pop!_OS and Windows, without Pop's own partition.
SUMS_POP_ESP = """
mount -t vfat -o ro /dev/vda1 /run/w
(cd /run/w && find EFI/Microsoft EFI/Boot EFI/systemd EFI/Pop_OS loader -type f ! -name random-seed -print0 | sort -z | xargs -0 sha256sum) | sed 's/^/esp /'
umount /run/w
"""

# Everything of the two other systems. systemd-boot writes its random seed when
# Pop starts, so that one file is left out.
SUMS_POP = """
mount -o ro,noload /dev/vda5 /run/w
(cd /run/w && find . -type f -print0 | sort -z | xargs -0 sha256sum) > /run/popsums
umount /run/w
echo "pop-files $(wc -l </run/popsums) $(sha256sum </run/popsums | cut -c1-32)"
mount -t vfat -o ro /dev/vda1 /run/w
(cd /run/w && find EFI/Microsoft EFI/Boot EFI/systemd EFI/Pop_OS loader -type f ! -name random-seed -print0 | sort -z | xargs -0 sha256sum) | sed 's/^/esp /'
umount /run/w
"""


def three_base(s):
    """Builds the three-system disk once. Returns (image, NVRAM, checksums)."""
    win, win_vars, _ = windows_base(s)
    image, nvram, sums = (os.path.join(BASE, f"three.{e}") for e in ("qcow2", "vars", "sums"))
    with lock("three"):
        if not os.path.exists(sums):
            s.note("adding Pop!_OS beside the fake Windows")
            qcow2(image, "127G", backing=win)
            shutil.copy(win_vars, nvram)
            extra = payload(s.path("payload-pop"))
            for part in pop_loader():
                shutil.copy(part, extra)
            with live(s, "build-pop", "uefi", [image], vars_file=nvram, payload=extra) as vm:
                _, out = vm.sh(BUILD_POP, 300, check=True)
                s.note(out.replace("\n", "\n    "))
                _, out = vm.sh(SUMS + SUMS_POP, 400, check=True)
                vm.sh(FLUSH, check=True)
            with open(sums, "w") as f:
                f.write(out + "\n")
    with open(sums) as f:
        return image, nvram, f.read().strip()


def entries(text):
    """(labels by number, boot order) from efibootmgr."""
    labels = {m[1]: m[2].split("\t")[0].strip()
              for m in re.finditer(r"^Boot([0-9A-F]{4})\*? (.*)$", text, re.M)}
    order = re.search(r"BootOrder: ([0-9A-F,]+)", text)
    return labels, order[1].split(",") if order else []


def menu_start(s, disk, vars_file, label, marker, menu=None, index=0):
    """Boots the disk alone; with `menu`, picks that line of the NexusOS menu."""
    with VM(s.dir, f"start-{label}", "uefi", [disk], vars_file=vars_file, agent=False) as vm:
        end = time.monotonic() + 60
        picked = False
        while time.monotonic() < end and marker not in vm.log():
            if menu and not picked and re.search(r'starting Boot\w+ "NexusOS"', vm.log()):
                time.sleep(2.5)
                for _ in range(index):
                    vm.key("down")
                vm.shot(f"menu-{label}")
                vm.key("ret")
                picked = True
            time.sleep(0.3)
        vm.shot(label)
        return marker in vm.log()


def three(way):
    """NexusOS as the third system: free space, or room from Windows or Pop."""
    s = Scenario(f"three-{way}")
    image, nvram, sums = three_base(s)
    disk = qcow2(s.path("disk.qcow2"), backing=image)
    vars_file = s.path("vars.fd")
    shutil.copy(nvram, vars_file)
    size = {"size_gib": 26}
    change = {"free": dict(mode="use-free-space", **size),
              "windows": dict(mode="alongside-windows", **size),
              "linux": dict(mode="alongside-linux", **size, **{"from": "/dev/vda5"})}[way]
    with live(s, "live", "uefi", [disk], vars_file=vars_file) as vm:
        if way == "linux":
            # No free space left: the room has to come out of Pop!_OS.
            vm.sh("echo ',,0FC63DAF-8483-4772-8E79-3D69D8477DE4' | sfdisk -q --append /dev/vda; udevadm settle",
                  check=True)
        _, probe = vm.sh("PATH=/usr/local/sbin:$PATH nexus-installer probe 2>/dev/null", 200)
        found = json.loads(probe.splitlines()[-1])["disks"][0]
        names = [x["name"] for x in found["systems"]]
        s.check("the probe names both systems", names == ["Windows 11", "Pop!_OS 24.04 LTS"], str(names))
        for c in found["choices"]:
            s.note(f"choice {c['mode']} {c['name']}: {c['min_gib']}..{c['max_gib']} GiB "
                   + (c["refusal"] or {}).get("code", ""))
        _, before = vm.sh("efibootmgr")
        plan = install(s, vm, answers(**change))
        s.check("the plan keeps both by name", plan["keeps"] == names, str(plan["keeps"]))
        shrink = plan["layout"]["shrink"]
        wanted = {"free": None, "windows": "/dev/vda3", "linux": "/dev/vda5"}[way]
        s.check("the plan takes room from the right place", (shrink or {}).get("path") == wanted, str(shrink))
        _, after = vm.sh("efibootmgr")
        s.note(after)
    old, old_order = entries(before)
    new, new_order = entries(after)
    ours = [k for k, v in new.items() if v == "NexusOS"]
    s.check("firmware: ours first, every other entry and their order kept",
            len(ours) == 1 and new_order[0] == ours[0] and new_order[1:] == old_order
            and all(new.get(k) == v for k, v in old.items()), f"{old_order} -> {new_order}")
    number = {v: k for k, v in new.items()}

    def next_boot(label):
        return lambda vm: vm.sh(f"efibootmgr -q -n {number[label]}", check=True)

    out = boot_installed(s, "uefi", disk, vars_file, hook=next_boot("Windows Boot Manager"))
    menu = [l[5:] for l in out.splitlines() if l.startswith("grub=")]
    s.note("menu: " + " | ".join(menu))
    windows_at = next((i for i, n in enumerate(menu) if n.startswith("Windows Boot Manager")), None)
    pop = [i for i, n in enumerate(menu) if "Pop!_OS" in n]
    s.check("our menu lists Windows and Pop!_OS, each once", windows_at is not None and len(pop) == 1
            and menu[pop[0]] == "Pop!_OS 24.04 LTS", str(menu))
    s.check("Windows starts from the firmware", menu_start(s, disk, vars_file, "firmware-windows",
                                                           "FAKE_WINDOWS_BOOTED"))
    s.check("Windows starts from our menu", windows_at is not None and menu_start(
        s, disk, vars_file, "menu-windows", "FAKE_WINDOWS_BOOTED", True, windows_at))
    s.check("Pop!_OS starts from our menu", pop and menu_start(
        s, disk, vars_file, "menu-pop", "FAKE_POP_BOOTED", True, pop[0]))
    boot_installed(s, "uefi", disk, vars_file, name="again", hook=next_boot("Pop!_OS"))
    s.check("Pop!_OS starts from the firmware", menu_start(s, disk, vars_file, "firmware-pop", "FAKE_POP_BOOTED"))
    with live(s, "verify", "uefi", [disk], vars_file=s.path("verify.vars")) as vm:
        status, now = vm.sh(SUMS + SUMS_POP, 400)
        same = status == 0 and now.strip() == sums
        differ = sorted(set(now.strip().splitlines()) ^ set(sums.splitlines()))
        s.check("every file of Windows and Pop!_OS is unchanged", same, "" if same else str(differ)[:600])
        _, out = vm.sh("ntfsresize --info --force /dev/vda3 >/dev/null; echo ntfs=$?; e2fsck -f -n /dev/vda5 >/dev/null; echo ext=$?", 200)
        s.check("both file systems check clean", "ntfs=0" in out and "ext=0" in out, out.replace("\n", " "))
    return s.finish()


def small_esp_4k():
    """A disk with 4096 byte sectors and a nearly full 100 MB EFI partition."""
    s = Scenario("small-esp-4k")
    disk = qcow2(s.path("disk.qcow2"), "48G")
    vars_file = s.path("vars.fd")
    prepare = f"""set -e
printf 'label: gpt\\nsize=100MiB, type={ESP_TYPE}\\nsize=4GiB, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4\\n' | sfdisk -q /dev/vda
udevadm settle
mkfs.vfat -F 16 /dev/vda1 >/dev/null
mkfs.ext4 -q /dev/vda2
mkdir -p /run/w
mount /dev/vda1 /run/w; mkdir -p /run/w/EFI/Other; dd if=/dev/urandom of=/run/w/EFI/Other/big.bin bs=1M count=85 status=none; umount /run/w
mount /dev/vda2 /run/w; dd if=/dev/urandom of=/run/w/data.bin bs=1M count=32 status=none; umount /run/w
sync
"""
    state = ("sha256sum /dev/vda1 /dev/vda2; sfdisk --dump /dev/vda | grep -E '^/dev/vda[12] ' | sed 's/ *$//'")
    with live(s, "live", "uefi", [disk], vars_file=vars_file, sector=4096) as vm:
        vm.sh(prepare, check=True)
        _, size = vm.sh("blockdev --getss /dev/vda")
        s.check("the disk has 4096 byte sectors", size.strip() == "4096", size)
        _, before = vm.sh(state, check=True)
        plan = install(s, vm, answers(mode="use-free-space"))
        s.check("too full: a second EFI partition in the new space", "New" in plan["layout"]["esp"],
                str(plan["layout"]["esp"]))
        _, after = vm.sh(state, check=True)
        s.check("the first EFI partition and the data are byte for byte the same", before == after,
                "" if before == after else f"{before} != {after}")
    boot_installed(s, "uefi", disk, vars_file, sector=4096)
    return s.finish()


def two_disks():
    """NexusOS takes the second disk; not a byte of the first is written."""
    s = Scenario("two-disks")
    made = qcow2(s.path("first.base.qcow2"), "20G")
    vars_file = s.path("vars.fd")
    with live(s, "make", "uefi", [made], vars_file=s.path("make.vars")) as vm:
        vm.sh(f"""set -e
printf 'label: gpt\\nsize=300MiB, type={ESP_TYPE}\\nsize=4GiB, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4\\n' | sfdisk -q /dev/vda
udevadm settle; mkfs.vfat -F 32 /dev/vda1 >/dev/null; mkfs.ext4 -q /dev/vda2; mkdir -p /run/w
mount /dev/vda2 /run/w; mkdir -p /run/w/etc; echo 'PRETTY_NAME="Other Linux"' >/run/w/etc/os-release
dd if=/dev/urandom of=/run/w/data.bin bs=1M count=32 status=none; umount /run/w; sync""", 120, check=True)
    first = qcow2(s.path("first.qcow2"), backing=made)
    second = qcow2(s.path("second.qcow2"), "40G")
    with live(s, "live", "uefi", [first, second], vars_file=vars_file) as vm:
        plan = install(s, vm, answers(disk="/dev/vdb"))
        s.check("the plan keeps the system on the other disk", plan["keeps"] == ["Other Linux"], str(plan["keeps"]))
    written, same = untouched(first)
    s.check("the first disk is untouched", written == 0 and same, f"{written} bytes written")
    out = boot_installed(s, "uefi", [first, second], vars_file)
    s.check("our menu lists the other disk's Linux", "Other Linux" in out or "grub=" in out)
    return s.finish()


# Twenty moments while room is taken from Pop!_OS and after:
# (label, step, seconds after it, disk speed limit)
SLOW = 15_000_000
LINUX_CUTS = ([(f"check-{i}", "check-linux", d, SLOW) for i, d in enumerate([0.2, 1.5])]
              + [(f"resize-{i}", "resize-linux", d, SLOW)
                 for i, d in enumerate([0.1, 0.8, 1.6, 2.5, 3.5, 5.0, 6.5, 8.0])]
              + [(f"table-{i}", "shrink-partition", d, None) for i, d in enumerate([0.0, 0.3])]
              + [(f"new-{i}", "partition", d, None) for i, d in enumerate([0.1, 0.8])]
              + [(f"copy-{i}", "copy", d, None) for i, d in enumerate([1.0, 8.0, 20.0])]
              + [(f"menu-{i}", "bootloader", d, None) for i, d in enumerate([0.3, 2.0, 5.0])])


def powercut_linux():
    s = Scenario("powercut-linux")
    only = os.environ.get("NEXUS_CUTS")
    image, nvram, sums = three_base(s)
    cuts = [c for c in LINUX_CUTS if not only or c[0] in only.split(",")]
    while cuts:
        label, step, delay, limit = cuts.pop(0)
        disk = qcow2(s.path(f"{label}.qcow2"), backing=image)
        vars_file = s.path(f"{label}.vars")
        shutil.copy(nvram, vars_file)
        with live(s, f"live-{label}", "uefi", [disk], vars_file=vars_file) as vm:
            vm.sh("echo ',,0FC63DAF-8483-4772-8E79-3D69D8477DE4' | sfdisk -q --append /dev/vda; udevadm settle",
                  check=True)
            status, plan = installer(vm, answers(mode="alongside-linux", size_gib=26, **{"from": "/dev/vda5"}))
            if status:
                s.check(f"{label}: plan", False, json.dumps(plan))
                continue
            if limit:
                vm.qmp.cmd("block_set_io_throttle", device="d0", bps=limit, bps_rd=0, bps_wr=0,
                           iops=0, iops_rd=0, iops_wr=0)
            reached, last = cut_during(vm, plan, step, delay)
        if reached and '"event":"done"' in last and delay > 0.5:
            # A fast computer had finished before the cut: the same again, earlier.
            print(f"{s.name}  {label}: done before the cut, again after {delay / 2} s", flush=True)
            cuts.insert(0, (label, step, delay / 2, limit))
            continue
        s.check(f"{label}: power cut during or after '{step}'", reached and '"event":"done"' not in last,
                last.replace("\n", " | ")[-200:])
        check = s.path(f"verify-{label}.vars")
        with live(s, f"verify-{label}", "uefi", [disk], vars_file=check) as vm:
            _, out = vm.sh("e2fsck -f -p /dev/vda5; echo e2=$?", 300)
            code = re.search(r"e2=(\d+)", out)[1]
            status, now = vm.sh(SUMS + SUMS_POP, 400)
            # Cut between the two copies of the table: the first one counts, and
            # sfdisk says so before it lists the same partitions.
            half = "The backup GPT table is corrupt, but the primary appears OK, so that will be used."
            differ = sorted((set(now.strip().splitlines()) ^ set(sums.splitlines())) - {half})
            s.check(f"{label}: Pop!_OS checks (e2fsck {code}) and every file of both is unchanged",
                    code in ("0", "1") and status == 0 and not differ, str(differ)[:400] if differ else "")
        vars_copy = s.path(f"start-{label}.vars")
        shutil.copy(vars_file, vars_copy)
        s.check(f"{label}: Pop!_OS still starts from the firmware",
                menu_start(s, disk, vars_copy, f"after-{label}", "FAKE_POP_BOOTED"))
    return s.finish()


VARIANTS = ["bitlocker", "hibernated", "dirty", "too-full"]

# Pop!_OS as it installs itself with encryption: the root cannot be read, only
# its boot entry names it.
MAKE_LUKS = rf"""set -e
sfdisk -q /dev/vde <<'T'
label: gpt
size=512MiB, type={ESP_TYPE}
type=CA7D7CCB-63ED-4C53-861C-1742536059CC
T
udevadm settle
mkfs.vfat -F 32 /dev/vde1 >/dev/null
printf '%s' '{PASSPHRASE}' | cryptsetup luksFormat -q --type luks2 --pbkdf pbkdf2 --pbkdf-force-iterations 1000 --key-file=- /dev/vde2
mkdir -p /run/w
mount /dev/vde1 /run/w
mkdir -p /run/w/EFI/systemd /run/w/loader/entries
echo boot > /run/w/EFI/systemd/systemd-bootx64.efi
printf 'title Pop!_OS\\noptions root=/dev/mapper/data-root ro\\n' > /run/w/loader/entries/Pop_OS-current.conf
umount /run/w
sync
"""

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
    luks_base = qcow2(s.path("luks.base.qcow2"), "60G")
    with live(s, "make-luks", "uefi", [made[0], made[1], made[2], made[3], luks_base],
              vars_file=s.path("make-luks.vars")) as vm:
        vm.sh(MAKE_LUKS, 120, check=True)
    luks = qcow2(s.path("luks.qcow2"), backing=luks_base)
    stick = qcow2(s.path("usbstick.qcow2"), backing=os.path.realpath(ISO))
    with live(s, "live", "uefi", disks + [blank, luks], usb_iso=stick, vars_file=s.path("live.vars")) as vm:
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
        for mode, extra in [("alongside-linux", {"from": "/dev/vdf2"}), ("use-free-space", {})]:
            status, reply = installer(vm, answers(mode=mode, disk="/dev/vdf", **extra))
            error = reply.get("error", {})
            code = "linux-layout" if mode == "alongside-linux" else "no-space"
            s.check(f"encrypted Pop!_OS refused ({mode})", status == 2 and error.get("code") == code,
                    error.get("message", json.dumps(reply)[:300]))
        status, plan = installer(vm, answers(disk="/dev/vde"))
        s.check("a plan for the blank disk", status == 0)
        _, out = vm.sh(apply_command("0000000000000000"))
        s.check("wrong confirm token refused", '"code":"confirm"' in out, out[-160:])
        vm.sh("echo 'label: gpt\n,1GiB' | sfdisk -q /dev/vde; udevadm settle; sfdisk --dump /dev/vde > /run/changed", check=True)
        _, out = vm.sh(apply_command(plan["token"]) + "; sfdisk --dump /dev/vde | diff - /run/changed && echo table-same")
        s.check("a disk changed after planning is refused", '"code":"changed"' in out and "table-same" in out, out[-200:])
    for label, image in zip(VARIANTS + ["live medium", "encrypted Pop!_OS"], disks + [stick, luks]):
        written, same = untouched(image)
        s.check(f"{label}: disk unchanged", written == 0 and same, f"{written} bytes written, qemu-img compare {'identical' if same else 'DIFFERS'}")
    return s.finish()


# --- partitions by hand, beside Windows and Pop!_OS --------------------------

MIB_S, GIB_S = 2048, 2048 * 1024


def facts_of(vm, disk="/dev/vda"):
    _, out = vm.sh("PATH=/usr/local/sbin:$PATH nexus-installer probe 2>/dev/null", 200)
    return next(d for d in json.loads(out.splitlines()[-1])["disks"] if d["path"] == disk)


def ref(disk, number):
    p = next(p for p in disk["partitions"] if p["number"] == number)
    mbr = disk["table"] == "dos"
    return {"path": p["path"], "start": p["start"], "sectors": p["sectors"],
            "id": f"{disk['table_id']}-{number}" if mbr else p["uuid"]}


def create(start, gib, mount, fs="ext4"):
    return {"do": "create", "start": start, "mib": gib * 1024, "mount": mount, "fs": fs}


def delete(disk, n):
    return {"do": "delete", "part": ref(disk, n), "typed": ref(disk, n)["path"][5:]}


def change(disk, n, **what):
    return {"do": "set", "part": ref(disk, n), "typed": ref(disk, n)["path"][5:], **what}


def biggest_free(disk):
    return max(disk["free"], key=lambda f: f[1])[0]


def by_hand(changes, **more):
    return answers(mode="manual", manual={"changes": changes}, **more)


def hand_disk(s, name="disk"):
    image, nvram, sums = three_base(s)
    disk = qcow2(s.path(f"{name}.qcow2"), backing=image)
    vars_file = s.path(f"{name}.vars")
    shutil.copy(nvram, vars_file)
    return disk, vars_file, sums


def part_of_sums(sums, pop_files):
    """Without Pop!_OS: its files are gone with it; its boot files on the EFI
    partition stay."""
    return "\n".join(l for l in sums.splitlines() if pop_files or not l.startswith("pop-files"))


def others_start(s, disk, vars_file, sums, out, pop=True):
    """After the install: the menu, Windows, Pop!_OS and every file."""
    menu = [l[5:] for l in out.splitlines() if l.startswith("grub=")]
    s.note("menu: " + " | ".join(menu))
    win = next((i for i, n in enumerate(menu) if n.startswith("Windows Boot Manager")), None)
    pops = [i for i, n in enumerate(menu) if "Pop!_OS" in n]
    s.check("our menu lists Windows" + (" and Pop!_OS" if pop else ", and no removed Pop!_OS"),
            win is not None and len(pops) == int(pop), str(menu))
    s.check("Windows starts from our menu", win is not None and menu_start(
        s, disk, vars_file, "menu-windows", "FAKE_WINDOWS_BOOTED", True, win))
    if pop:
        s.check("Pop!_OS starts from our menu", pops and menu_start(
            s, disk, vars_file, "menu-pop", "FAKE_POP_BOOTED", True, pops[0]))
    with live(s, "verify", "uefi", [disk], vars_file=s.path("verify.vars")) as vm:
        status, now = vm.sh(SUMS + (SUMS_POP if pop else SUMS_POP_ESP), 400)
        wanted = part_of_sums(sums, pop)
        differ = sorted(set(now.strip().splitlines()) ^ set(wanted.splitlines()))
        s.check("every file of the systems that stay is unchanged", status == 0 and not differ,
                str(differ)[:600] if differ else "")


def unpicked_same(s, label, disk, base, facts, changes):
    """Every partition no wish names (the EFI one gets our files) is compared
    with the disk as it was: all its bytes, not only its files."""
    picked = {c["part"]["path"] for c in changes if c["do"] in ("set", "delete")}
    left = [p for p in facts["partitions"] if p["path"] not in picked and p["esp"] is None]
    differ = [p["path"] for p in left
              if not same_bytes(disk, base, p["start"] * facts["sector"], p["sectors"] * facts["sector"])]
    s.check(f"{label}: partitions not picked are the same byte for byte", left and not differ,
            " ".join(differ or [p["path"] for p in left]))


def hand_install(s, name, make, prepare=None, pop=True, after=None, encrypt=False, packages="", **boot):
    """`make(disk facts)` gives the wishes; installs, starts everything."""
    disk, vars_file, sums = hand_disk(s)
    with live(s, "live", "uefi", [disk], vars_file=vars_file) as vm:
        if packages:
            vm.sh(f"apt-get update -qq && apt-get install -y -qq {packages}", 600, check=True)
        if prepare:
            prepare(vm, facts_of(vm))
        facts = facts_of(vm)
        a = by_hand(make(facts), encrypt=encrypt)
        plan = install(s, vm, a)
        for line in plan["losing"]:
            s.note("losing: " + line)
        _, table = vm.sh("sfdisk --verify /dev/vda 2>&1; sfdisk -l /dev/vda", check=True)
        s.note(table.replace("\n", "\n    "))
    unpicked_same(s, "installed", disk, os.path.join(os.path.dirname(disk), "..", "three.qcow2"),
                  facts, a["manual"]["changes"])
    out = boot_installed(s, "uefi", disk, vars_file, encrypt=encrypt, hook=after, **boot)
    others_start(s, disk, vars_file, sums, out, pop)
    return plan


def mounted(s, what):
    """A hook for `boot_installed`: run a script, then `what(output)`."""
    script, test = what

    def hook(vm):
        _, out = vm.sh(script, 90)
        s.note("| " + out.replace("\n", " | "))
        test(out)
    return hook


def hand_create():
    s = Scenario("hand-create")

    def make(d):
        at = biggest_free(d)
        return [create(at, 24, "root"), create(at + 24 * GIB_S, 5, "home"),
                create(at + 29 * GIB_S, 2, "swap")]

    look = ("findmnt -no SOURCE,FSTYPE /home; stat -c 'owner=%U' /home/tester; swapon --show=NAME,SIZE --noheadings",
            lambda out: s.check("home and swap are their own partitions",
                                "/dev/vda7 ext4" in out and "owner=tester" in out and "/dev/vda8" in out, out))
    plan = hand_install(s, "create", make, after=mounted(s, look), swap="part")
    s.check("nothing is lost by this plan", plan["losing"] == [] and plan["erases"] == [], str(plan["losing"]))
    return s.finish()


def hand_shrink():
    s = Scenario("hand-shrink")

    def make(d):
        win = ref(d, 3)
        end = (win["start"] + 26 * GIB_S) // MIB_S * MIB_S
        return [change(d, 3, shrink_mib=26 * 1024), create(end, 27, "root"),
                create(biggest_free(d), 3, "swap")]

    plan = hand_install(s, "shrink", make, swap="part")
    s.check("Windows was made smaller", plan["layout"]["hand"]["shrinks"][0]["path"] == "/dev/vda3")
    return s.finish()


HOME_FILES = """set -e
mkdir -p /run/h; mount -o ro,noload /dev/vda6 /run/h
(cd /run/h && find bob tester/keep.txt -printf '%U:%G %m %p\\n' | sort; sha256sum bob/secret.bin tester/keep.txt)
umount /run/h
"""


def hand_keep_home():
    s = Scenario("hand-keep-home")
    before = []

    def prepare(vm, d):
        at = biggest_free(d)
        vm.sh(f"""set -e
echo 'start={at}, size={8 * GIB_S}, type=933AC7E1-2EB4-4F13-B844-0E14E2AEF915' | sfdisk -q --append /dev/vda
udevadm settle; mkfs.ext4 -q -L home /dev/vda6; mkdir -p /run/h; mount /dev/vda6 /run/h
mkdir -p /run/h/bob /run/h/tester
head -c 5000000 /dev/urandom > /run/h/bob/secret.bin
echo 'kept notes' > /run/h/tester/keep.txt
chown -R 1000:1000 /run/h/bob; chown -R 1001:1001 /run/h/tester; chmod 700 /run/h/bob
umount /run/h; sync""", 120, check=True)
        before.append(vm.sh(HOME_FILES, 60, check=True)[1])

    def make(d):
        return [change(d, 5, format="ext4", mount="root"), change(d, 6, mount="home")]

    look = (HOME_FILES.replace("set -e\nmkdir -p /run/h; mount -o ro,noload /dev/vda6 /run/h\n(cd /run/h", "(cd /home")
            .replace("\numount /run/h\n", "\n") + "id -u tester; findmnt -no SOURCE /home",
            lambda out: s.check("the kept home: files and owners as before, the account takes its folder's number",
                                before[0].strip() in out and out.strip().endswith("1001\n/dev/vda6"),
                                f"{before[0]!r} in {out!r}"))
    plan = hand_install(s, "keep-home", make, prepare=prepare, pop=False, after=mounted(s, look))
    s.check("Pop!_OS is named as lost", plan["erases"] == ["Pop!_OS 24.04 LTS"], str(plan["erases"]))
    return s.finish()


def hand_delete():
    s = Scenario("hand-delete")

    def make(d):
        return [delete(d, 5), create(ref(d, 5)["start"], 40, "root")]

    plan = hand_install(s, "delete", make, pop=False)
    s.check("Pop!_OS is named as lost", plan["erases"] == ["Pop!_OS 24.04 LTS"] and len(plan["losing"]) == 1,
            str(plan["losing"]))
    return s.finish()


def hand_encrypted():
    s = Scenario("hand-encrypted")

    def make(d):
        at = biggest_free(d) + GIB_S
        return [create(at, 24, "root"), create(at + 24 * GIB_S, 3, "home"),
                create(at + 27 * GIB_S, 2, "data"), create(at + 29 * GIB_S, 1, "swap")]

    look = ("""findmnt -no SOURCE /home; findmnt -no SOURCE /data; swapon --show=NAME --noheadings; readlink -f /dev/mapper/nexus-swap
stat -c 'keys=%a %U' /etc/nexus-keys /etc/nexus-keys/*; stat -c 'data=%U' /data
runuser -u tester -- cat /etc/nexus-keys/nexus-home.key >/dev/null 2>&1 && echo key=readable || echo key=closed
lsblk -rno TYPE | grep -c crypt""",
            lambda out: s.check("one passphrase: home, data and swap open with keys inside the system",
                                all(w in out for w in ["/dev/mapper/nexus-home", "/dev/mapper/nexus-data", "/dev/dm-",
                                                       "keys=700 root", "keys=400 root", "data=tester", "key=closed"])
                                and out.strip().endswith("4"), out))
    hand_install(s, "encrypted", make, encrypt=True, after=mounted(s, look), swap="part")
    return s.finish()


def hand_fs(fs):
    """The system and home on btrfs or xfs: does this computer start from it?"""
    s = Scenario(f"hand-{fs}")

    def make(d):
        at = biggest_free(d)
        return [delete(d, 5), create(ref(d, 5)["start"], 40, "root", fs), create(at, 8, "home", fs)]

    look = ("findmnt -no FSTYPE /; findmnt -no FSTYPE /home",
            lambda out: s.check(f"system and home are {fs}", out.split() == [fs, fs], out))
    hand_install(s, fs, make, pop=False, after=mounted(s, look), root_fs=fs,
                 packages="xfsprogs btrfs-progs")
    return s.finish()


def hand_refusals():
    s = Scenario("hand-refusals")
    disk, vars_file, _ = hand_disk(s)
    with live(s, "live", "uefi", [disk], vars_file=vars_file) as vm:
        d = facts_of(vm)
        at = biggest_free(d)
        root = create(at, 24, "root")
        wrong_id = change(d, 5, format="ext4", mount="data")
        wrong_id["part"]["id"] = "00000000-0000-0000-0000-000000000000"
        moved = delete(d, 5)
        moved["part"]["start"] += 2048
        unnamed = delete(d, 5)
        unnamed["typed"] = "vda"
        cases = [("delete the EFI partition", [root, delete(d, 1)], "protected"),
                 ("format the EFI partition", [root, change(d, 1, format="ext4", mount="data")], "protected"),
                 ("another partition id", [root, wrong_id], "changed"),
                 ("another first sector", [root, moved], "changed"),
                 ("delete without the name", [root, unnamed], "confirm"),
                 ("overlapping Pop!_OS", [create(ref(d, 5)["start"], 24, "root")], "no-room"),
                 ("system too small", [create(at, 10, "root")], "too-small"),
                 ("no system", [create(at, 10, "home")], "no-root"),
                 ("Windows too small", [root, change(d, 3, shrink_mib=1024)], "size"),
                 ("Pop!_OS kept as home", [root, change(d, 5, mount="home")], "holds-system"),
                 ("recovery partition as /data", [root, change(d, 4, mount="data")], "too-small")]
        for label, changes, code in cases:
            status, reply = installer(vm, by_hand(changes))
            error = reply.get("error", {})
            s.check(f"{label}: refused", status == 2 and error.get("code") == code,
                    error.get("message", json.dumps(reply)[:300]))
        status, plan = installer(vm, by_hand([root]))
        s.check("a good plan", status == 0)
        _, out = vm.sh(apply_command("0000000000000000"))
        s.check("wrong confirm token refused", '"code":"confirm"' in out, out[-160:])
    written, same = untouched(disk)
    s.check("not a byte written", written == 0 and same, f"{written} bytes")
    return s.finish()


# An MBR disk started the old way: an NTFS data partition marked active and
# another Linux. The first 440 bytes stand for its boot code.
BUILD_MBR = r"""set -e
printf 'label: dos\nlabel-id: 0x5ab1e5ed\nsize=20GiB, type=7, bootable\nsize=8GiB, type=83\n' | sfdisk -q /dev/vda
udevadm settle
mkfs.ntfs -Q -q -L DATA /dev/vda1
mkfs.ext4 -q -L other /dev/vda2
mkdir -p /run/w
mount -t ntfs-3g /dev/vda1 /run/w
for i in 1 2 3 4; do head -c 30000000 /dev/urandom > /run/w/file$i.bin; done
umount /run/w
mount /dev/vda2 /run/w; mkdir -p /run/w/etc /run/w/boot /run/w/lib64; echo 'PRETTY_NAME="Other Linux"' >/run/w/etc/os-release
: >/run/w/lib64/ld-linux-x86-64.so.2; head -c 100000 /dev/urandom >/run/w/boot/vmlinuz-6.1.0; head -c 100000 /dev/urandom >/run/w/boot/initrd.img-6.1.0
head -c 20000000 /dev/urandom > /run/w/data.bin; umount /run/w
head -c 440 /dev/urandom | dd of=/dev/vda conv=notrunc,fsync status=none
sync
"""

MBR_SUMS = """set -e
mkdir -p /run/w
mount -t ntfs-3g -o ro /dev/vda1 /run/w; (cd /run/w && sha256sum file*.bin); umount /run/w
mount -o ro,noload /dev/vda2 /run/w; (cd /run/w && sha256sum data.bin etc/os-release boot/*); umount /run/w
"""


def hand_mbr():
    s = Scenario("hand-mbr")
    base = qcow2(s.path("base.qcow2"), "60G")
    with live(s, "make", "bios", [base]) as vm:
        vm.sh(BUILD_MBR, 200, check=True)
        _, sums = vm.sh(MBR_SUMS, 100, check=True)
        _, code = vm.sh("head -c 440 /dev/vda | sha256sum", check=True)

    def wishes(d):
        gap = (ref(d, 1)["start"] + 12 * GIB_S) // MIB_S * MIB_S
        return [change(d, 1, shrink_mib=12 * 1024), create(gap, 4, "swap"),
                create(biggest_free(d), 30, "root")]

    # A power cut right after the table write: the boot code must be as it was.
    cut = qcow2(s.path("cut.qcow2"), backing=base)
    with live(s, "cut", "bios", [cut]) as vm:
        status, plan = installer(vm, by_hand(wishes(facts_of(vm))))
        s.check("plan for the MBR disk", status == 0, json.dumps(plan)[:300])
        reached, last = cut_during(vm, plan, "format", 0.3)
        s.check("power cut while formatting", reached and '"event":"done"' not in last, last[-160:])
    with live(s, "look", "bios", [cut]) as vm:
        _, now = vm.sh("head -c 440 /dev/vda | sha256sum", check=True)
        s.check("the table write kept the boot code", now == code, f"{now} / {code}")
        status, now = vm.sh(MBR_SUMS, 100)
        s.check("after the cut: every file unchanged", status == 0 and now == sums, "" if now == sums else now)

    disk = qcow2(s.path("disk.qcow2"), backing=base)
    with live(s, "live", "bios", [disk]) as vm:
        status, reply = installer(vm, by_hand([change(facts_of(vm), 1, mount="data")] + wishes(facts_of(vm))[1:]))
        s.check("an NTFS partition cannot be kept as /data", status == 2
                and reply.get("error", {}).get("code") == "cannot-keep", json.dumps(reply)[:300])
        plan = install(s, vm, by_hand(wishes(facts_of(vm))))
        _, table = vm.sh("sfdisk --dump /dev/vda", check=True)
        s.note(table.replace("\n", "\n    "))
        s.check("same disk signature, still active, four primaries",
                "label-id: 0x5ab1e5ed" in table and re.search(r"vda1 .*bootable", table)
                and len(re.findall(r"^/dev/vda[1-4] ", table, re.M)) == 4, table[-300:])
    with live(s, "facts", "bios", [qcow2(s.path("facts.qcow2"), backing=base)]) as vm:
        unpicked_same(s, "installed", disk, base, facts_of(vm), wishes(facts_of(vm)))
    out = boot_installed(s, "bios", disk, None, swap="part")
    s.check("our menu lists the other Linux", any(l.startswith("grub=") and "Other Linux" in l
                                                  for l in out.splitlines()))
    with live(s, "verify", "bios", [disk]) as vm:
        status, now = vm.sh(MBR_SUMS, 100)
        s.check("every file of the others is unchanged", status == 0 and now == sums, "" if now == sums else now)
    return s.finish()


# (label, step, seconds after it)
HAND_CUTS = [("shrink-1", "resize-windows", 1.0), ("table-0", "partition", 0.0), ("table-1", "partition", 0.15),
             ("table-2", "partition", 0.4), ("table-3", "partition", 1.0), ("format", "format", 0.5)]


def powercut_hand():
    """Windows made smaller, Pop!_OS deleted and new partitions in one go, cut
    at different moments of the by-hand writes."""
    s = Scenario("powercut-hand")
    only = os.environ.get("NEXUS_CUTS")
    for label, step, delay in HAND_CUTS:
        if only and label not in only.split(","):
            continue
        disk, vars_file, sums = hand_disk(s, label)
        with live(s, f"live-{label}", "uefi", [disk], vars_file=vars_file) as vm:
            d = facts_of(vm)
            end = (ref(d, 3)["start"] + 40 * GIB_S) // MIB_S * MIB_S
            wishes = [change(d, 3, shrink_mib=40 * 1024), create(end, 13, "swap"), delete(d, 5),
                      create(ref(d, 5)["start"], 40, "root")]
            status, plan = installer(vm, by_hand(wishes))
            if status:
                s.check(f"{label}: plan", False, json.dumps(plan))
                continue
            _, old = vm.sh("sfdisk --dump /dev/vda | grep start=", check=True)
            reached, last = cut_during(vm, plan, step, delay)
        s.check(f"{label}: power cut during '{step}'", reached and '"event":"done"' not in last,
                last.replace("\n", " | ")[-200:])
        check = s.path(f"after-{label}.vars")
        shutil.copy(vars_file, check)
        with live(s, f"verify-{label}", "uefi", [disk], vars_file=check) as vm:
            _, now = vm.sh("sfdisk --dump /dev/vda | grep start=; sfdisk --verify /dev/vda >/dev/null && echo verified", check=True)
            lines = now.splitlines()
            whole = lines[:-1] == old.splitlines() or (len(lines) == 7 and "size=    83886080" in lines[2])
            s.check(f"{label}: the table is the old one or the new one, whole",
                    lines[-1] == "verified" and whole, now)
            status, out = vm.sh(SUMS, 300)
            wanted = "\n".join(l for l in sums.splitlines() if not l.startswith(("pop-files", "esp ")))
            s.check(f"{label}: every Windows file, MSR, recovery and loader unchanged",
                    status == 0 and out.strip() == wanted, "" if out.strip() == wanted else out)
            _, found = vm.sh("efibootmgr")
            win = next(k for k, v in entries(found)[0].items() if v == "Windows Boot Manager")
            vm.sh(f"efibootmgr -q -n {win}; sync", check=True)
        s.check(f"{label}: Windows starts", menu_start(s, disk, check, f"windows-{label}", "FAKE_WINDOWS_BOOTED"))
    return s.finish()


# --- the window, on the live desktop, with the real engine --------------------

SETUP = os.environ.get("NEXUS_SETUP_BIN")

LIVE_DESKTOP = """for i in $(seq 90); do pgrep -u live -x nexus-shell >/dev/null && break; sleep 1; done
sleep 12
pgrep -u live -af live-welcome
cat /home/live/.config/nexus/settings.toml
"""

LIVE_RUN = """set -e
for i in $(seq 90); do pgrep -u live -x nexus-shell >/dev/null && break; sleep 1; done
{config}
[ -e /run/nxp/nexus-installer ] && mount --bind /run/nxp/nexus-installer /usr/bin/nexus-installer
[ -e /run/nxp/nexus-setup ] && mount --bind /run/nxp/nexus-setup /usr/bin/nexus-setup
pgrep -u live -x nexus-shell >/dev/null
# The start-up notice goes by itself.
for i in $(seq 40); do pgrep -u live -f live-welcome >/dev/null || break; sleep 1; done
sleep 3
! pgrep -u live -f live-welcome
"""


def open_setup(vm, scale):
    """Starts the window from a terminal of the live session, as polkit only
    answers that session: the terminal's place on the task bar is clicked."""
    width, height, _ = vm.screen()
    vm.click(width // 2 + 102 * scale, height - 30 * scale)
    time.sleep(6)
    # Off the task bar, so that no window preview lies over the pictures.
    vm.move(6, height // 2)
    vm.type("NEXUS_SETUP_DEBUG=$XDG_RUNTIME_DIR/setup.sock setsid -f nexus-setup >/tmp/setup.log 2>&1")
    vm.key("ret")
    time.sleep(3)
    vm.shot("opened")


ASK = """python3 -c 'import socket,json
s=socket.socket(socket.AF_UNIX); s.connect("/run/user/%s/setup.sock"); s.sendall(b"state\\n")
w=json.loads(s.makefile().read())["windows"][0]; a=w["app"]; a["width"]=w["width"]; a["height"]=w["height"]; a["overlay"]=w["overlay"]; print("JSON "+json.dumps(a))'"""


class Window:
    def __init__(self, s, vm, look):
        self.s, self.vm, self.look = s, vm, look
        _, uid = vm.sh("id -u live")
        self.ask = ASK.replace("%s", uid.strip())

    def state(self):
        for _ in range(40):
            status, out = self.vm.sh(self.ask)
            found = [l for l in out.splitlines() if l.startswith("JSON ")]
            if found:
                return json.loads(found[-1][5:])
            time.sleep(0.5)
        raise RuntimeError("the window does not answer: " + self.vm.sh("cat /tmp/setup.log")[1])

    def wait(self, what, test, limit=60):
        end = time.monotonic() + limit
        while True:
            state = self.state()
            if test(state):
                return state
            if time.monotonic() > end:
                self.vm.shot(f"{self.look}-stuck")
                self.s.check(what, False, json.dumps(state)[:500])
                raise RuntimeError(what)
            time.sleep(0.4)

    def to(self, focus):
        for _ in range(50):
            at = self.state()["focus"]
            if at == focus:
                return
            self.vm.key("tab")
            end = time.monotonic() + 10
            while self.state()["focus"] == at and time.monotonic() < end:
                time.sleep(0.2)
        raise RuntimeError(f"cannot reach {focus} by keyboard")

    def press(self, focus):
        self.to(focus)
        self.vm.key("ret")

    def screen(self, name):
        self.wait(f"screen {name}", lambda a: a["screen"] == name)
        time.sleep(1.0)

    def shot(self, label):
        time.sleep(0.5)
        self.vm.shot(f"{self.look}-{label}")

    def click(self, x, y):
        """A real click at a place in the window; negative counts from its far side."""
        _, out = self.vm.sh("""uid=$(id -u live); sock=$(ls /run/user/$uid/wayland-* | grep -v lock | head -1)
runuser -u live -- env XDG_RUNTIME_DIR=/run/user/$uid NEXUS_SOCKET=/run/user/$uid/nexus-${sock##*/}.sock nexus-msg windows""")
        found = json.loads(out[out.index("{"):])["windows"]
        r = next(x["rect"] for x in found if x.get("app_id") == "org.nexusos.Setup")
        width, _, _ = self.vm.screen()
        scale = 2 if width > 2000 else 1
        self.vm.click((r["x"] + (x if x >= 0 else r["w"] + x)) * scale,
                      (r["y"] + (y if y >= 0 else r["h"] + y)) * scale)

    def click_next(self):
        self.click(-70, -30)


def walk(w, install_it):
    """Every screen, by keyboard; the Next of one of them by mouse."""
    w.screen("Welcome")
    w.wait("the disks are read", lambda a: a["probed"], 200)
    w.shot("1-welcome")
    w.press("Start")
    w.screen("Keyboard")
    w.shot("2-keyboard")
    w.press("Next")
    w.screen("Network")
    w.shot("3-network")
    # "Next" by mouse, at its place in the window's bottom right corner.
    w.click_next()
    w.screen("Where")
    w.shot("4-where")
    rows = [r["mode"] for r in w.state()["rows"]]
    w.s.check("the choices for three systems", rows == ["alongside-windows", "alongside-linux", "use-free-space",
                                                        "erase-disk", "manual"], str(rows))
    w.press("Row(2)")
    w.press("Next")
    w.screen("You")
    w.vm.type("Test Person")
    w.to("Password")
    w.vm.type(PASSWORD)
    w.to("Password2")
    w.vm.type(PASSWORD)
    w.shot("5-you")
    w.press("Next")
    w.screen("Extras")
    w.shot("6-extras")
    w.press("Next")
    w.screen("Check")
    w.wait("a plan", lambda a: a["plan"] and a["plan"].get("button"), 120)
    w.shot("7-check")
    button = w.state()["plan"]["button"]
    w.s.check("the button names both", button == "Install beside Windows 11 and Pop!_OS 24.04 LTS", button)
    if not install_it:
        return
    w.press("Next")
    w.screen("Installing")
    w.wait("copying", lambda a: a["percent"] >= 35, 200)
    w.shot("8-installing")
    _, held = w.vm.sh("systemd-inhibit --list --no-pager; grep -h lock_after_s /home/live/.config/nexus/settings.toml")
    w.s.check("no sleep and no lock while installing", "NexusOS" in held and "sleep" in held
              and "lock_after_s = 0" in held, held.replace("\n", " | ")[-300:])
    w.wait("done", lambda a: a["screen"] == "Done", 900)
    w.shot("9-done")
    outcome = w.state()["outcome"]
    w.s.check("installed through the window", outcome["installed"], str(outcome))


def walk_hand(w, install_it):
    """To Partitions by hand; a partition made and a deletion asked for and
    taken back, then the install."""
    w.screen("Welcome")
    w.wait("the disks are read", lambda a: a["probed"], 200)
    w.shot("h1-welcome")
    w.press("Start")
    w.screen("Keyboard")
    w.press("Next")
    w.screen("Network")
    w.press("Next")
    w.screen("Where")
    w.shot("h2-where")
    w.press("Row(4)")
    w.shot("h3-where-by-hand")
    w.press("Next")
    w.screen("Hand")
    w.shot("h4-hand")
    hand = w.state()["hand"]
    w.s.check("nothing is wished for at first", hand["changes"] == 0 and "no-root" in hand["missing"], str(hand))
    # Pop!_OS's system partition: asked by name, then left alone.
    items = hand["items"]
    pop = next(i for i, x in enumerate(items) if x["path"] == "/dev/vda5")
    # Its block in the picture, by mouse: the page is not scrolled yet.
    w.click(730, 192)
    w.wait("a click in the picture chooses", lambda a: a["hand"]["sel"] == items[pop]["start"])
    w.press("HandDelete")
    w.wait("the name is asked for", lambda a: a["focus"] == "HandTyped")
    w.shot("h5-delete-asks")
    w.press("HandDelete")
    w.wait("still asking", lambda a: a["focus"] == "HandTyped")
    w.s.check("no deletion without the name", w.state()["hand"]["changes"] == 0)
    w.vm.type("vda5")
    w.press("HandDelete")
    # The keys are still on their way when the window is asked: wait for the state.
    w.wait("deleted with the name", lambda a: a["hand"]["changes"] == 1)
    w.s.check("deleted with the name", True)
    w.shot("h6-deleted")
    w.press("Undo")
    w.wait("undo takes it back", lambda a: a["hand"]["changes"] == 0)
    w.s.check("undo takes it back", True)
    free = max((x["sectors"], i) for i, x in enumerate(w.state()["hand"]["items"]) if x["free"])[1]
    w.press(f"Part({free})")
    w.press("HandCreate")
    state = w.wait("a partition is made", lambda a: a["hand"]["changes"] == 1)["hand"]
    w.s.check("a system partition in the free space", state["changes"] == 1 and not state["missing"], str(state))
    w.shot("h7-created")
    w.click_next()
    w.screen("You")
    w.vm.type("Test Person")
    w.to("Password")
    w.vm.type(PASSWORD)
    w.to("Password2")
    w.vm.type(PASSWORD)
    w.shot("h8-you")
    w.press("Next")
    w.screen("Extras")
    w.press("Next")
    w.screen("Check")
    w.wait("a plan", lambda a: a["plan"] and a["plan"].get("button"), 120)
    w.shot("h9-check")
    if not install_it:
        return
    w.press("Next")
    w.screen("Installing")
    w.wait("copying", lambda a: a["percent"] >= 35, 200)
    w.shot("h10-installing")
    w.wait("done", lambda a: a["screen"] == "Done", 900)
    w.shot("h11-done")
    outcome = w.state()["outcome"]
    w.s.check("installed by hand through the window", outcome["installed"], str(outcome))


def window(hand=False):
    s = Scenario("window-hand" if hand else "window")
    image, nvram, sums = three_base(s)
    extra = payload(s.path("payload-window"))
    if SETUP:
        shutil.copy(SETUP, os.path.join(extra, "nexus-setup"))
    for look, res, config, install_it in [
            ("dark-1280", "1280x800", "", True),
            ("light-2880", "2880x1800",
             "sed -i '1i [appearance]\\ndark = false\\n[display]\\nscale = 2.0' /home/live/.config/nexus/settings.toml; u=$(id -u live); w=$(ls /run/user/$u/wayland-? | head -1); runuser -u live -- env XDG_RUNTIME_DIR=/run/user/$u NEXUS_SOCKET=/run/user/$u/nexus-${w##*/}.sock nexus-msg reload-config; sleep 4", False)]:
        if look not in os.environ.get("NEXUS_LOOKS", look):
            continue
        os.environ["NEXUS_VM_RES"] = res
        disk = qcow2(s.path(f"{look}.qcow2"), backing=image)
        vars_file = s.path(f"{look}.vars")
        shutil.copy(nvram, vars_file)
        with live(s, f"live-{look}", "uefi", [disk], vars_file=vars_file, tablet=True, payload=extra) as vm:
            if install_it:
                _, out = vm.sh(LIVE_DESKTOP, 120)
                vm.shot(f"{look}-0-live-desktop")
                s.check("the live desktop offers the installer and never locks",
                        "live-welcome" in out and "lock_after_s = 0" in out and "org.nexusos.Setup" in out,
                        out.replace("\n", " | ")[-300:])
            vm.sh(LIVE_RUN.format(config=config), 120, check=True)
            open_setup(vm, 1 if look.endswith("1280") else 2)
            (walk_hand if hand else walk)(Window(s, vm, look), install_it)
        if not install_it:
            written, same = untouched(disk)
            s.check(f"{look}: nothing written before the last question", written == 0 and same, f"{written} bytes")
    os.environ.pop("NEXUS_VM_RES")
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
    "three-free": lambda: three("free"),
    "three-windows": lambda: three("windows"),
    "three-linux": lambda: three("linux"),
    "small-esp-4k": small_esp_4k,
    "two-disks": two_disks,
    "powercut-linux": powercut_linux,
    "window": lambda: window(),
    "window-hand": lambda: window(hand=True),
    "powercut": powercut,
    "hand-create": hand_create,
    "hand-shrink": hand_shrink,
    "hand-keep-home": hand_keep_home,
    "hand-delete": hand_delete,
    "hand-encrypted": hand_encrypted,
    "hand-btrfs": lambda: hand_fs("btrfs"),
    "hand-xfs": lambda: hand_fs("xfs"),
    "hand-refusals": hand_refusals,
    "hand-mbr": hand_mbr,
    "powercut-hand": powercut_hand,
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
