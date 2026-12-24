"""The archive engine's own tests in an installed system: only there can its
helpers (7-Zip, bsdtar, unar, par2) run in their sandbox.
usage: archive_test.py FOLDER_WITH_TEST_PROGRAMS (needs the disk of `install_test.py uefi`)"""
import os
import sys

from install_test import BASE, USER, Scenario, qcow2
from vmlib import VM

PACKAGES = "bubblewrap libarchive-tools 7zip unar par2 xz-utils"


def main(programs):
    s = Scenario("archive")
    base = os.path.join(BASE, "uefi")
    disk = qcow2(s.path("disk.qcow2"), backing=os.path.join(base, "disk.qcow2"))
    with VM(s.dir, "installed", "uefi", [disk], vars_file=os.path.join(base, "vars.fd"), payload=programs) as vm:
        vm.ready()
        vm.sh("systemctl is-system-running --wait", 150)
        code, out = vm.sh(f"for p in {PACKAGES}; do dpkg -s $p >/dev/null 2>&1 || echo $p; done")
        if out.strip():
            s.note("installed for this test: " + out.replace("\n", " "))
            vm.sh(f"apt-get update -q >/dev/null 2>&1; DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends {PACKAGES}", 300)
        vm.sh("mkdir -p /run/p; modprobe 9pnet_virtio; mount -t 9p -o trans=virtio,ro nxp /run/p")
        for name in sorted(os.listdir(programs)):
            code, out = vm.sh(f"cd /tmp && runuser -u {USER} -- env NEXUS_NEED_SANDBOX=1 /run/p/{name} 2>&1 | grep -E 'FAILED|panicked|left:|right:|cannot run|^test result|errors' | cut -c1-300", 120)
            s.check(name, "test result: ok" in out and "FAILED" not in out, out.strip())
        vm.sh("systemctl poweroff")
    return s.finish()


if __name__ == "__main__":
    sys.exit(0 if main(sys.argv[1]) else 1)
