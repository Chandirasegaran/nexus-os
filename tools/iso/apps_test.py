#!/usr/bin/env python3
"""The app manager on an installed NexusOS in QEMU.

    tools/iso/apps_test.py DISK VARS BINS [STEP...]

DISK and VARS are an installed UEFI machine made by test-install.sh (copied,
never written), BINS a folder with release builds of nexus-appd and nexus-apps.
Steps, in order: setup packages window-files full-disk power-cut stop undo-boot
undo-window. Everything lands in $NEXUS_VM_DIR (default build/vm/apps).
"""
import os
import pathlib
import shutil
import sys
import time

sys.dont_write_bytecode = True
from vmlib import VM, login_screen  # noqa: E402

# The account install_test.py makes on the machines it installs.
USER, PASSWORD = "tester", "nx-test-password"
REPO = pathlib.Path(__file__).resolve().parents[2]
BUILD = next((p for p in REPO.parents if p.name == "build"), REPO / "build")
OUT = pathlib.Path(os.environ.get("NEXUS_VM_DIR", BUILD / "vm" / "apps"))
PAYLOAD = OUT / "payload"
DISK, VARS = OUT / "disk.qcow2", OUT / "vars.fd"
FAILED = []

# Small packages made in the guest, and a repository of them.
HELPERS = r"""
R=/var/tmp/nx; mkdir -p $R/repo
deb() { # name version [depends] [postinst]
    d=$R/build/$1-$2; rm -rf $d; mkdir -p $d/DEBIAN $d/usr/share/$1
    echo $2 >$d/usr/share/$1/version
    printf 'Package: %s\nVersion: %s\nArchitecture: all\nMaintainer: Test <test@invalid>\nDescription: test package\n' $1 $2 >$d/DEBIAN/control
    [ -z "${3:-}" ] || echo "Depends: $3" >>$d/DEBIAN/control
    if [ -n "${4:-}" ]; then printf '#!/bin/sh\n%s\n' "$4" >$d/DEBIAN/postinst; chmod 755 $d/DEBIAN/postinst; fi
    dpkg-deb --root-owner-group -b $d $R/repo/$1_$2_all.deb >/dev/null
}
index() {
    (cd $R/repo && for f in *.deb; do dpkg-deb -f $f
        printf 'Filename: ./%s\nSize: %s\nSHA256: %s\n\n' $f $(stat -c %s $f) $(sha256sum $f | cut -d' ' -f1); done >Packages)
    apt-get update -qq -o Dir::Etc::sourcelist=sources.list.d/nx.list -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=0
}
v() { dpkg-query -W -f='${db:Status-Status} ${Version}' $1 2>/dev/null || echo none; }
a() { /usr/libexec/nexus-appd "$@"; }
"""


def check(name, ok, detail=""):
    print(f"{'PASS' if ok else 'FAIL'} {name}" + ("" if ok else f": {str(detail)[-600:]}"), flush=True)
    if not ok:
        FAILED.append(name)
    return ok


def boot(name):
    vm = VM(str(OUT), name, "uefi", [str(DISK)], vars_file=str(VARS), payload=str(PAYLOAD), tablet=True)
    vm.ready(240)
    vm.sh("systemctl is-system-running --wait", 180)
    return vm


def run(vm, script, limit=300):
    return vm.sh(HELPERS + script, limit)


def off(vm):
    vm.sh("sync; systemctl poweroff --no-block", 30)
    try:
        vm.proc.wait(90)
    finally:
        vm.kill()


def prepare_payload(bins):
    shutil.rmtree(PAYLOAD, ignore_errors=True)
    (PAYLOAD / "bin").mkdir(parents=True)
    for name in ("nexus-appd", "nexus-apps"):
        shutil.copy(pathlib.Path(bins) / name, PAYLOAD / "bin" / name)
    shutil.copytree(REPO / "distro/overlay", PAYLOAD / "overlay", symlinks=True)
    shutil.copytree(REPO / "apps/nexus-apps/data", PAYLOAD / "data")


def setup():
    """The new parts, put where the image puts them."""
    with boot("setup") as vm:
        code, out = vm.sh(r"""set -e
mkdir -p /mnt/p; modprobe 9pnet_virtio; mount -t 9p -o trans=virtio,version=9p2000.L,ro nxp /mnt/p
o=/mnt/p/overlay
install -m755 /mnt/p/bin/nexus-appd /usr/libexec/nexus-appd
install -m755 /mnt/p/bin/nexus-apps /usr/bin/nexus-apps
install -D -m755 $o/etc/grub.d/11_nexus_undo /etc/grub.d/11_nexus_undo
for f in etc/systemd/system/nexus-appd.service etc/systemd/system/nexus-appd-repair.service \
    etc/systemd/system/nexus-boot-good.service etc/systemd/system/nexus-undo.service etc/systemd/system/nexus-undo.target \
    etc/xdg/mimeapps.list usr/share/dbus-1/system-services/org.nexusos.Apps1.service \
    usr/share/dbus-1/system.d/org.nexusos.Apps1.conf usr/share/polkit-1/actions/org.nexusos.apps.policy; do
  install -D -m644 $o/$f /$f
done
install -D -m644 /mnt/p/data/org.nexusos.Apps.desktop /usr/share/applications/org.nexusos.Apps.desktop
for i in $(seq 60); do apt-get update -qq && break; sleep 2; done
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq dpkg-repack appstream bubblewrap >/dev/null
systemctl daemon-reload; systemctl reload dbus
systemctl enable nexus-appd-repair.service nexus-boot-good.service
mkdir -p /usr/share/nexusos
for f in /usr/bin/nexus-* /usr/libexec/nexus-*; do ldd "$f" 2>/dev/null; done |
  sed -n 's/.* => \(\/[^ ]*\) .*/\1/p' | sort -u | xargs -r readlink -f | sort -u |
  xargs -r dpkg -S 2>/dev/null | cut -d: -f1 | sort -u >/usr/share/nexusos/protected-packages
echo "deb [trusted=yes] file:/var/tmp/nx/repo ./" >/etc/apt/sources.list.d/nx.list
/usr/libexec/nexus-appd boot-good
update-grub 2>&1
grep -c 'Undo the last update' /boot/grub/grub.cfg
""", 900)
        check("setup: parts in place and the boot entry written", code == 0, out)
        off(vm)


def packages():
    with boot("packages") as vm:
        code, out = run(vm, r"""set -e
deb nx-lib 1.0; deb nx-app 1.0 nx-lib; index
a run '{"Install":["nx-app"]}' >/dev/null; [ "$(v nx-app)" = "installed 1.0" ]; echo install
deb nx-lib 2.0; deb nx-app 2.0 'nx-lib (>= 2.0)'; index
a run '{"Update":["nx-app"]}' >/dev/null; [ "$(v nx-app)" = "installed 2.0" ]; [ -f /boot/nexus-undo-available ]; echo upgrade
no() { if "$@"; then echo "ACCEPTED $*"; exit 1; fi; }
no a run '{"Remove":{"names":["nx-ap."],"purge":false}}'; no a run '{"Install":["-oDebug=1"]}'; echo names
a run '{"Remove":{"names":["nx-app"],"purge":false}}' >/dev/null; [ "$(v nx-app)" != "installed 2.0" ]; echo remove
head -c 200 $R/repo/nx-app_2.0_all.deb >$R/broken.deb; no a inspect $R/broken.deb; echo broken
for p in greetd libwayland-client0 sudo systemd; do
  if a run "{\"Remove\":{\"names\":[\"$p\"],\"purge\":false}}"; then echo "REMOVED $p"; exit 1; fi
done
echo desktop-kept
# Not from a session on the screen: polkit says no.
no runuser -u nobody -- busctl --system call org.nexusos.Apps1 /org/nexusos/Apps1 org.nexusos.Apps1 Run sb '{"Install":["nx-app"]}' false; echo polkit
""")
        for word, name in [("install", "install"), ("upgrade", "upgrade keeps an undo"),
                           ("names", "patterns and options refused"), ("remove", "remove"),
                           ("broken", "a broken .deb refused"), ("desktop-kept", "the desktop cannot be removed"),
                           ("polkit", "no change without a session on the screen")]:
            check(name, word in out.split("\n"), out)
        off(vm)


def full_disk():
    with boot("full-disk") as vm:
        code, out = run(vm, r"""
deb nx-lib 1.0; rm -f $R/repo/nx-lib_2.0_all.deb $R/repo/nx-app_2.0_all.deb; deb nx-app 1.0 nx-lib; index
a run '{"Install":["nx-app"]}' >/dev/null
deb nx-lib 2.0; deb nx-app 2.0 'nx-lib (>= 2.0)'; index
free=$(df --output=avail -B1M / | tail -1)
fallocate -l $((free - 60))M /var/tmp/nx/ballast
out=$(a run '{"Update":["nx-app"]}' 2>&1); echo "said: $out"; echo "now $(v nx-app)"
rm /var/tmp/nx/ballast
""")
        check("full disk: the update waits, with words for it",
              "No room to keep an undo" in out and "now installed 1.0" in out, out)
        off(vm)


def power_cut():
    vm = boot("power-cut")
    with vm:
        run(vm, r"""
deb nx-slow 1.0 '' '[ -e /var/tmp/nx/slept ] || { touch /var/tmp/nx/slept; sync; sleep 600; }'; index; sync
systemd-run --unit=nx-cut /usr/libexec/nexus-appd run '{"Install":["nx-slow"]}'
for i in $(seq 120); do [ -e /var/tmp/nx/slept ] && break; sleep 0.5; done; sync
""")
        # Leaving the block kills QEMU: the power cut.
    with boot("after-cut") as vm:
        code, out = run(vm, "v nx-slow; echo audit=$(dpkg --audit | wc -l); a status")
        check("power cut: finished at the next start, and said",
              "installed 1.0" in out and "audit=0" in out and "has been finished" in out, out)
        off(vm)


def stop():
    """The service and the repair are stopped in the middle of a package."""
    with boot("stop") as vm:
        _, out = run(vm, r"""
deb nx-nap 1.0 '' 'sleep 20'; deb nx-doze 1.0 '' 'sleep 20'; index
call() { busctl --system --timeout=200 call org.nexusos.Apps1 /org/nexusos/Apps1 org.nexusos.Apps1 Run sb "$1" false; }
(call '{"Install":["nx-nap"]}' >$R/first 2>&1 &)
sleep 5
systemd-inhibit --list | grep -c 'Installing or updating apps' | sed 's/^/inhibitors=/'
began=$(date +%s); systemctl stop --no-block nexus-appd; sleep 1
call '{"Install":["nx-doze"]}' 2>&1 | sed 's/^/second: /'
systemctl stop nexus-appd; echo waited=$(($(date +%s) - began))
echo "pkg $(v nx-nap) audit=$(dpkg --audit | wc -l) active=$(systemctl is-active nexus-appd)"
ls /var/lib/nexus/apps/busy 2>&1
echo "first: $(cat $R/first)"; journalctl -b -u nexus-appd -o cat --no-pager | tail -8
""")
        check("stop: the running install finishes first",
              "pkg installed 1.0 audit=0 active=inactive" in out and "No such file" in out, out)
        check("stop: no new job, and shutdown is held off",
              "shutting down" in out and "inhibitors=0" not in out, out)
        _, out = run(vm, r"""
dpkg --unpack $R/repo/nx-doze_1.0_all.deb >/dev/null; touch /var/lib/nexus/apps/busy
systemctl start --no-block nexus-appd-repair; sleep 5; systemctl stop nexus-appd-repair
echo "pkg $(v nx-doze) audit=$(dpkg --audit | wc -l)"
""")
        check("stop: the repair finishes first", "pkg installed 1.0 audit=0" in out, out)
        off(vm)


def upgraded(vm):
    return run(vm, r"""
a run '{"Remove":{"names":["nx-app","nx-lib"],"purge":true}}' >/dev/null 2>&1
rm -rf /var/lib/nexus/apps/undo /boot/nexus-undo-available
rm -f $R/repo/*.deb; deb nx-lib 1.0; deb nx-app 1.0 nx-lib; index
a run '{"Install":["nx-app"]}' >/dev/null
deb nx-lib 2.0; deb nx-app 2.0 'nx-lib (>= 2.0)'; index
a run '{"Update":["nx-app"]}' >/dev/null; v nx-app; ls /boot/nexus-undo-available
""")


def undo_boot():
    with boot("before-undo") as vm:
        _, out = upgraded(vm)
        check("an update to take back", "installed 2.0" in out, out)
        # GRUB's own "start this one next": what choosing it in the menu does,
        # without keys that have to be timed to a hidden menu.
        code, out = vm.sh("grep -c '^menuentry \"Undo the last update\"' /boot/grub/grub.cfg && "
                          "grub-reboot 'Undo the last update' && grub-editenv list")
        off(vm)
    if not check("the boot menu has the undo", code == 0 and "next_entry=Undo" in out, out):
        return
    with VM(str(OUT), "undo-boot", "uefi", [str(DISK)], vars_file=str(VARS), agent=False) as vm:
        time.sleep(12)
        vm.shot("undo-running")
        # It restarts by itself; with -no-reboot that ends QEMU.
        try:
            vm.proc.wait(240)
            restarted = True
        except Exception:  # noqa: BLE001
            restarted = False
            vm.shot("undo-stuck")
        check("the undo from the boot menu restarts", restarted)
    with boot("after-undo") as vm:
        _, out = run(vm, "v nx-app; v nx-lib; ls /boot/nexus-undo-available 2>&1")
        check("undo from the boot menu", out.count("installed 1.0") == 2 and "No such file" in out, out)
        off(vm)


def session(vm):
    """Logs in on the screen; returns how to start a program in that session."""
    vm.wait_screen(login_screen, 90)
    vm.type(PASSWORD + "\n")
    code, out = vm.sh(f"""uid=$(id -u {USER})
for i in $(seq 60); do
  sock=$(ls /run/user/$uid/wayland-* 2>/dev/null | grep -v lock | head -1)
  [ -n "$sock" ] && pgrep -u {USER} -x nexus-shell >/dev/null && break
  sleep 1
done
sleep 4; echo ${{sock##*/}}""", 90)
    sock = out.strip().split("\n")[-1]
    return f"systemd-run --user --machine={USER}@.host -q --collect -E WAYLAND_DISPLAY={sock}"


def shots(vm, name, wait=4):
    time.sleep(wait)
    vm.shot(name)


def window_files():
    """A harmful archive and a .deb opened in the window."""
    with boot("window-files") as vm:
        start = session(vm)
        _, out = run(vm, f"""
h=/home/{USER}; mkdir -p $h/bad/x $h/out; ln -s /home/{USER}/out $h/bad/x/link
printf '#!/bin/sh\\n' >$h/bad/x/run; chmod 755 $h/bad/x/run
tar -C $h/bad -cf $h/evil-1.0.tar x
mkdir -p $h/good/tool; printf '#!/bin/sh\\n' >$h/good/tool/tool; chmod 4755 $h/good/tool/tool
tar -C $h/good -czf $h/tool-1.0.tar.gz tool
deb nx-file 1.0; cp $R/repo/nx-file_1.0_all.deb $h/
chown -R {USER}: $h/bad $h/out $h/good $h/*.tar $h/*.tar.gz $h/*.deb""")
        for file, shot in [("evil-1.0.tar", "window-evil"), ("tool-1.0.tar.gz", "window-archive"),
                           ("nx-file_1.0_all.deb", "window-deb")]:
            vm.sh(f"{start} /usr/bin/nexus-apps /home/{USER}/{file}")
            shots(vm, shot, 6)
        _, out = vm.sh(f"ls -A /home/{USER}/out | wc -l; ls /home/{USER}/.local/share/nexus-apps")
        check("a harmful archive writes nothing outside", out.split("\n")[0].strip() == "0", out)
        off(vm)


def undo_window():
    with boot("window-undo") as vm:
        _, out = upgraded(vm)
        check("an update to take back from the window", "installed 2.0" in out, out)
        start = session(vm)
        vm.sh(f"{start} /usr/bin/nexus-apps --page updates")
        shots(vm, "window-updates", 6)
        vm.key("ctrl", "z")
        shots(vm, "window-undo-ask", 2)
        vm.key("ret")
        shots(vm, "window-undo-password", 4)
        vm.type(PASSWORD + "\n")
        # One short question at a time, so that a late answer shows where.
        out, said = "", []
        for _ in range(30):
            time.sleep(4)
            try:
                _, out = vm.sh("dpkg-query -W -f='${Version} ' nx-app nx-lib; pgrep -c 'apt-get|dpkg'", 40, each=said.append)
            except TimeoutError:
                vm.shot("window-undo-stuck")
                print("guest said:", said[-5:], flush=True)
                raise
            if out.startswith("1.0 1.0"):
                break
        shots(vm, "window-undone", 3)
        check("undo from the window", out.startswith("1.0 1.0"), out)
        off(vm)


STEPS = {"setup": setup, "packages": packages, "window-files": window_files, "full-disk": full_disk,
         "power-cut": power_cut, "stop": stop, "undo-boot": undo_boot, "undo-window": undo_window}


def main():
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    disk, nvram, bins, *wanted = sys.argv[1:]
    OUT.mkdir(parents=True, exist_ok=True)
    wanted = wanted or list(STEPS)
    prepare_payload(bins)
    if "setup" in wanted:
        # A copy of its own: the installer tests make theirs anew at any time.
        shutil.copy(disk, DISK)
        shutil.copy(nvram, VARS)
    for name in wanted:
        print(f"== {name}", flush=True)
        try:
            STEPS[name]()
        except Exception as e:  # noqa: BLE001
            check(name, False, repr(e))
    print("ALL PASS" if not FAILED else f"FAIL {len(FAILED)}: {', '.join(FAILED)}")
    sys.exit(bool(FAILED))


if __name__ == "__main__":
    main()
