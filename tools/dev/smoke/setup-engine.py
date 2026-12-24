#!/usr/bin/env python3
"""Stands in for nexus-installer in the smoke test of the setup window.

A Lenovo-like disk: Windows 11, Pop!_OS and free space. FAKE_MODE changes how
it behaves: "refuse" (the plan), "fail" or "die" (the install).
It writes nothing but $FAKE_OUT.
"""
import json
import os
import sys
import time

MODE = os.environ.get("FAKE_MODE", "")
OUT = os.environ.get("FAKE_OUT", "/dev/null")
SECTOR = 512
GIB = 2 * 1024 * 1024  # sectors


def part(n, start, gib, kind, fstype, **more):
    return {"number": n, "path": f"/dev/vda{n}", "start": start, "sectors": int(gib * GIB),
            "kind": kind, "fstype": fstype, **more}


def choice(mode, name="", part_path=None, least=24, most=0, default=0, refusal=None):
    return {"mode": mode, "from": part_path, "name": name, "min_gib": least, "max_gib": most,
            "default_gib": default, "refusal": refusal}


def probe():
    at = 2048
    parts = []
    for n, gib, kind, fstype, more in [
            (1, 1, "C12A7328-F81F-11D2-BA4B-00A0C93EC93B", "vfat", {"esp": {"free_bytes": 500 << 20}}),
            (2, 200, "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7", "ntfs", {"windows": True}),
            (3, 150, "0FC63DAF-8483-4772-8E79-3D69D8477DE4", "ext4", {"linux": "Pop!_OS 24.04 LTS"})]:
        parts.append(part(n, at, gib, kind, fstype, **more))
        at += int(gib * GIB)
    disk = {
        "path": "/dev/vda", "bytes": 476 << 30, "sector": SECTOR, "model": "SKHynix 512GB",
        "table": "gpt", "partitions": parts, "free": [[at, 125 * GIB]],
        "systems": [
            {"kind": "windows", "name": "Windows 11", "part": "/dev/vda2", "free_bytes": 120 << 30},
            {"kind": "linux", "name": "Pop!_OS 24.04 LTS", "part": "/dev/vda3", "free_bytes": 90 << 30},
        ],
        "choices": [
            choice("alongside-windows", "Windows 11", "/dev/vda2", most=220, default=110),
            choice("alongside-linux", "Pop!_OS 24.04 LTS", "/dev/vda3",
                   refusal={"code": "linux-layout", "message":
                            "Pop!_OS 24.04 LTS is encrypted, and cannot be made smaller here. Make free space "
                            "inside that system or in Windows, then choose \"Free space\". Nothing was changed."}),
            choice("use-free-space", most=125, default=125),
            choice("erase-disk", default=475),
        ],
    }
    return {"firmware": "uefi", "ram_mib": 16000, "nvidia_gpu": True, "disks": [disk]}


def plan(answers):
    if MODE == "refuse":
        return {"error": {"code": "changed", "message": "The disk is in use. Nothing was changed."}}
    start = 2048 + 351 * GIB
    keeps = [] if answers["mode"] == "erase-disk" else ["Windows 11", "Pop!_OS 24.04 LTS"]
    erases = ["Windows 11", "Pop!_OS 24.04 LTS"] if not keeps else []
    size = (answers.get("size_gib") or 100) * GIB
    return {
        "token": "t1", "fingerprint": "f", "answers": answers, "keeps": keeps, "erases": erases,
        "changes": ["Back up the partition table of /dev/vda.",
                    "Use only unused space. No existing partition is changed or formatted.",
                    "Create a NexusOS partition.", f"Set language {answers['locale']}."],
        "warnings": ["BitLocker is on: keep its recovery key at hand."],
        "layout": {"disk": "/dev/vda", "uefi": True, "table": "gpt", "wipe": not keeps, "shrink": None,
                   "bios_boot": None, "esp": {"Existing": "/dev/vda1"}, "boot": None,
                   "root": {"New": {"start": start, "sectors": size}}, "swap_mib": 8192, "dual_boot": bool(keeps)},
    }


def emit(value):
    print(json.dumps(value), flush=True)


def main():
    args = sys.argv[1:]
    with open(OUT, "a") as f:
        f.write(" ".join(args) + "\n")
    if args[0] == "probe":
        emit(probe())
    elif args[0] == "plan":
        answers = json.load(sys.stdin)
        with open(OUT, "a") as f:
            f.write("answers " + json.dumps(answers) + "\n")
        emit(plan(answers))
    elif args[0] == "apply":
        secrets = json.load(sys.stdin)
        with open(OUT, "a") as f:
            f.write(f"password-on-stdin {len(secrets['password'])}\n")
        for step, percent, message in [("backup", 3, "Saving a copy of the partition table"),
                                       ("copy", 40, "Copying NexusOS"),
                                       ("bootloader", 92, "Installing the boot menu")]:
            emit({"event": "progress", "step": step, "percent": percent, "message": message})
            time.sleep(1.5)
        if MODE == "die":
            sys.exit(3)
        if MODE == "fail":
            emit({"event": "error", "message": "copying the system failed: No space left on device",
                  "disk_state": "Your other systems start as before. The NexusOS partitions are unfinished."})
            sys.exit(1)
        emit({"event": "done", "warnings": ["BitLocker is on: keep its recovery key at hand."],
              "others": ["Windows 11", "Pop!_OS 24.04 LTS"]})


main()
