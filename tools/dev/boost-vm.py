#!/usr/bin/env python3
"""Run boost-netns.sh in a throwaway virtual machine: the live ISO in QEMU, with
no network card. Needs KVM, qemu and 7z, and a folder PAY holding
nexus-system-helper (built for Debian 13) and python3-dbusmock's `dbusmock`.

    tools/dev/boost-vm.py ISO PAY WORK
"""
import pathlib
import re
import shutil
import socket
import subprocess
import sys
import tarfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[2]
iso, pay, work = (pathlib.Path(a).resolve() for a in sys.argv[1:4])
shutil.rmtree(work, ignore_errors=True)
work.mkdir(parents=True)
subprocess.run(["7z", "e", f"-o{work}", str(iso), "live/vmlinuz", "live/initrd.img"],
               check=True, stdout=subprocess.DEVNULL)
with tarfile.open(work / "payload.tar", "w") as tar:
    for name in ("tools/dev/boost-netns.sh", "tools/dev/smoke/boost-mocks.py"):
        tar.add(ROOT / name, f"src/{name}")
    tar.add(pay / "nexus-system-helper", "target/release/nexus-system-helper")
    tar.add(pay / "dbusmock", "py/dbusmock")

sock = work / "serial.sock"
qemu = subprocess.Popen(
    ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "2", "-m", "2048",
     "-display", "none", "-nic", "none", "-kernel", work / "vmlinuz", "-initrd", work / "initrd.img",
     "-append", "boot=live components systemd.debug_shell=ttyS0 systemd.unit=multi-user.target console=tty0",
     "-cdrom", iso, "-drive", f"file={work / 'payload.tar'},format=raw,if=virtio,readonly=on",
     "-serial", f"unix:{sock},server,nowait"])
count = 0


def run(command, timeout=60):
    """In the root shell on the serial port. The marker is computed by the
    shell, so its echo never matches."""
    global count
    count += 1
    link.sendall(f"{command}; echo END$((1000+{count}))\n".encode())
    marker, data, end = f"END{1000 + count}".encode(), b"", time.time() + timeout
    while time.time() < end and marker not in data:
        try:
            data += link.recv(65536)
        except TimeoutError:
            pass
    text = re.sub(r"\x1b\[[0-9;?]*[a-zA-Z]", "", data.decode(errors="replace")).replace("\r", "")
    return text.split(marker.decode())[0], marker in data


try:
    for _ in range(100):
        try:
            link = socket.socket(socket.AF_UNIX)
            link.connect(str(sock))
            break
        except OSError:
            time.sleep(0.1)
    link.settimeout(1)
    if not any(run("true", 5)[1] for _ in range(40)):
        sys.exit("the VM gave no shell")
    run("stty -echo; bind 'set enable-bracketed-paste off'; export PAGER=cat")
    run("systemctl is-system-running --wait; mkdir -p /t && tar xf /dev/vda -C /t", 180)
    out, done = run("uname -r; ip -V; cd /t/src && NEXUS_BOOST_THROWAWAY=1 CARGO_TARGET_DIR=/t/target "
                    "PYTHONPATH=/t/py timeout 600 bash tools/dev/boost-netns.sh 2>&1; echo EXIT $?", 700)
    (work / "netns.log").write_text(out)
    print(out)
    sys.exit(0 if done and "EXIT 0" in out else 1)
finally:
    qemu.kill()
    qemu.wait()
