#!/usr/bin/env python3
"""Boot the live ISO in QEMU and run vm_guest.py in it (NetworkManager and the
hotspot on simulated radios). Run on the host: tools/dev/smoke-system.sh vm
Needs KVM, qemu and docker. Everything lands in build/vm/system."""
import os
import pathlib
import re
import shutil
import socket
import subprocess
import sys
import time

REPO = pathlib.Path(__file__).resolve().parents[4]
# The checkout's build folder, also from a worktree that lives inside it.
BUILD = next((p for p in REPO.parents if p.name == "build"), REPO / "build")
WORK = BUILD / "vm" / "system"
ISO = pathlib.Path(os.environ.get("NEXUS_ISO", BUILD / "iso-next2" / "nexusos-0.1.0-amd64.iso"))
VOLUME = os.environ.get("NEXUS_TARGET_VOLUME", "nexusos-target-system")
OVERLAY = [
    "etc/systemd/system/nexus-system.service",
    "etc/systemd/system/nexus-privacy.service",
    "etc/systemd/system/geoclue.service.d/nexus.conf",
    "usr/lib/udev/rules.d/72-nexus-privacy.rules",
    "usr/lib/udev/rules.d/74-nexus-privacy.rules",
    "usr/share/dbus-1/system-services/org.nexusos.System1.service",
    "usr/share/dbus-1/system.d/org.nexusos.System1.conf",
    "usr/share/polkit-1/actions/org.nexusos.system.policy",
]
# Test names given after "vm" run only those.
WANTED = " ".join(a for a in sys.argv[1:] if a.isidentifier())


def docker(*args):
    subprocess.run(["docker", "run", "--rm", *args], check=True)


def prepare():
    payload = WORK / "payload"
    (payload / "bin").mkdir(parents=True, exist_ok=True)
    (payload / "debs").mkdir(exist_ok=True)
    docker("--init", "--cpus", "8", "--memory", "5g", "-v", f"{REPO}:/src", "-v", f"{VOLUME}:/target",
           "-v", "nexusos-registry:/opt/cargo/registry", "-e", "CARGO_TARGET_DIR=/target", "-w", "/src",
           "nexusos-shell-test", "cargo", "build", "-q", "--release", "-p", "nexus-system")
    docker("-v", f"{VOLUME}:/target:ro", "-v", f"{payload}/bin:/o", "nexusos-dev", "sh", "-c",
           "cp /target/release/nexus-system-demo /target/release/nexus-system-helper /o/")
    if not list((payload / "debs").glob("hostapd_*.deb")):
        docker("-v", f"{payload}/debs:/o", "debian:trixie", "sh", "-c",
               "apt-get update -qq && apt-get install -y -qq --download-only --no-install-recommends "
               "hostapd dnsmasq-base iw >/dev/null && cp /var/cache/apt/archives/*.deb /o/")
    for name in ("common.py", "vm_guest.py", "vm_session.py", "vm_demo.py"):
        shutil.copy(pathlib.Path(__file__).parent / name, payload / name)
    # The files the image gets for the helper.
    shutil.rmtree(payload / "overlay", ignore_errors=True)
    overlay = REPO / "distro/overlay"
    for name in OVERLAY:
        (payload / "overlay" / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(overlay / name, payload / "overlay" / name)
    subprocess.run(["tar", "cf", WORK / "payload.tar", "-C", payload, "."], check=True)
    if not (WORK / "vmlinuz").exists():
        docker("-v", f"{ISO.parent}:/iso:ro", "-v", f"{WORK}:/o", "nexusos-iso-builder", "sh", "-c",
               "for f in vmlinuz initrd.img; do xorriso -osirrox on -indev /iso/%s -extract /live/$f /o/$f; done" % ISO.name)


class Serial:
    """The root shell systemd puts on the serial port."""

    def __init__(self, path):
        for _ in range(100):
            try:
                self.socket = socket.socket(socket.AF_UNIX)
                self.socket.connect(str(path))
                break
            except OSError:
                time.sleep(0.1)
        self.socket.settimeout(1)
        self.count = 0

    def run(self, command, timeout=60, live=None):
        self.count += 1
        # The marker is computed by the shell, so its echo never matches.
        self.socket.sendall(f"{command}; echo END$((1000+{self.count}))\n".encode())
        marker = f"END{1000 + self.count}".encode()
        data, end = b"", time.time() + timeout
        while time.time() < end and marker not in data:
            try:
                new = self.socket.recv(65536)
                data += new
                if live:
                    live.write(new)
                    live.flush()
            except TimeoutError:
                pass
        text = re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]", "", data.decode(errors="replace")).replace("\r", "")
        return text.split(marker.decode())[0], marker in data


def main():
    WORK.mkdir(parents=True, exist_ok=True)
    prepare()
    sock = WORK / "serial.sock"
    sock.unlink(missing_ok=True)
    qemu = subprocess.Popen(
        ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "2", "-m", "2048",
         "-display", "none", "-nic", "none", "-kernel", WORK / "vmlinuz", "-initrd", WORK / "initrd.img",
         "-append", "boot=live components systemd.debug_shell=ttyS0 systemd.unit=multi-user.target console=tty0",
         "-cdrom", ISO, "-drive", f"file={WORK / 'payload.tar'},format=raw,if=virtio,readonly=on",
         "-serial", f"unix:{sock},server,nowait"],
    )
    try:
        shell = Serial(sock)
        for _ in range(40):
            if shell.run("true", 5)[1]:
                break
        else:
            sys.exit("the VM gave no shell")
        shell.run("stty -echo; bind 'set enable-bracketed-paste off'; export PAGER=cat SYSTEMD_PAGER=cat")
        shell.run("systemctl is-system-running --wait; mkdir -p /t && tar xf /dev/vda -C /t", 180)
        limit = int(os.environ.get("NEXUS_VM_LIMIT", 900))
        # Written as it comes, so that a hang shows where it is.
        with open(WORK / "guest-live.log", "wb") as live:
            out, done = shell.run(f"python3 -B -u /t/vm_guest.py {WANTED} 2>&1", limit, live)
        if not done:
            state = "ps -eo pid,etimes,stat,wchan:24,args --sort=-etimes | grep -v '\\[' | tail -n 45; journalctl -b --no-pager -n 40"
            shell.socket.sendall(b"\x03")
            stuck, _ = shell.run(state, 20)
            (WORK / "guest-stuck.log").write_text(stuck)
            print(f"no end after {limit} s; see guest-live.log and guest-stuck.log")
        (WORK / "guest.log").write_text(out)
        print(out)
        kept, _ = shell.run("tail -n 40 /t/demo.jsonl | cut -c1-600; tail -n 15 /t/hostapd.log /t/dnsmasq.log")
        (WORK / "guest-tail.log").write_text(kept)
        sys.exit(0 if done and ", 0 failed" in out else 1)
    finally:
        qemu.kill()
        qemu.wait()


main()
