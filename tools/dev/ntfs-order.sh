#!/usr/bin/env bash
# A power cut at any moment while ntfsresize makes a volume smaller: no file may
# lose its content. Works on an image file, in a container that is thrown away:
#   docker run --rm --cap-add SYS_ADMIN --device /dev/fuse -v LIB:/lib.so:ro ... ntfs-order.sh [/lib.so]
# It needs ntfs-3g, strace and python3. Without a library it shows the fault.
#
# The disk may store what was written since the last sync in any order. The
# worst case is tried at every write that changes the file system's own records:
# that one is stored, and nothing else since the last sync.
set -euo pipefail
lib="${1:-}"
work="$(mktemp -d)"
trap 'umount "$work/m" 2>/dev/null || true; rm -rf "$work"' EXIT
cd "$work"
truncate -s 160M before
mkntfs -F -q -Q before 2>/dev/null
mkdir m
ntfs-3g before m
# Fill it, big files and small ones, then keep some that lie behind the new end.
i=0
while head -c $((i % 3 ? 700123 + i : 9000)) /dev/urandom >"m/f$i" 2>/dev/null; do i=$((i + 1)); done
rm -f "m/f$i"
sync
umount m
end=$((90 * 256))
behind=()
for f in $(seq 0 $((i - 1))); do
    at=$(ntfsinfo -F "/f$f" -v before 2>/dev/null | awk '/Runlist:/ { on = 1; next } on && /0x/ { print $2; exit }')
    [[ -n $at ]] && ((at > end)) && behind+=("$f")
done
ntfs-3g before m
declare -A keep
for f in "${behind[@]:0:24}"; do keep[$f]=1; done
for f in $(seq 0 $((i - 1))); do [[ -n ${keep[$f]:-} ]] || rm "m/f$f"; done
sync
echo "${#keep[@]} files behind the new end"
(cd m && find . -type f -print0 | sort -z | xargs -0 sha256sum) >sums
umount m
cp before after
# The library's own fdatasync must be seen too, so strace watches the calls.
env=()
[[ -n $lib ]] && env=(-E "LD_PRELOAD=$lib")
echo y | strace -o trace -xx -s 70000 -e trace=write,pwrite64,lseek,fsync,fdatasync,openat "${env[@]}" \
    ntfsresize -f -f --size 90M after >out 2>&1 || { tail -5 out; exit 1; }
if [[ -n $lib ]]; then grep -q '^nexus-write-order: on' out || { echo "FAIL: the library was not loaded"; exit 1; }; fi
python3 -I - "$work" <<'PY'
import hashlib, os, re, subprocess, sys
os.chdir(sys.argv[1])
want = dict(reversed(l.rstrip("\n").split("  ", 1)) for l in open("sums"))
data = lambda t: bytes.fromhex(t.replace("\\x", ""))
fd = None; pos = 0; writes = []; epoch = 0
for l in open("trace"):
    if m := re.match(r'openat\(\S+ "([^"]*)", (O_RDWR\S*?)[,)].*= (\d+)$', l):
        if data(m[1]).endswith(b"after"): fd = m[3]
    elif fd and (m := re.match(r"lseek\((\d+), .*= (\d+)$", l)) and m[1] == fd: pos = int(m[2])
    elif fd and (m := re.match(r'(p?write)(?:64)?\((\d+), "([^"]*)"(\.*), (\d+)(?:, (\d+))?\)\s+= (\d+)$', l)) and m[2] == fd:
        assert not m[4], "the trace is cut short"
        at = int(m[6]) if m[1] == "pwrite" else pos
        writes.append((epoch, m[1] == "pwrite", at, data(m[3])))
        if m[1] == "write": pos += int(m[7])
    elif fd and (m := re.match(r"f(?:data)?sync\((\d+)\)\s+= 0$", l)) and m[1] == fd: epoch += 1
    # read() moves the place too; the tool seeks before every write.
moved = sum(not w[1] for w in writes)
print(f"{moved} clusters moved, {len(writes) - moved} record writes, {epoch} syncs")
assert moved > 1000
image = open("before", "r+b"); stored = 0; bad = 0; tried = 0; last_end = None
def put(w): image.seek(w[2]); image.write(w[3])
def files():
    image.flush()
    lost = []
    for name, sum_ in want.items():
        got = subprocess.run(["ntfscat", "-f", "before", name[2:]], capture_output=True).stdout
        if hashlib.sha256(got).hexdigest() != sum_: lost.append(name)
    return lost
first = next(i for i, w in enumerate(writes) if not w[1])
names = 0
for i, w in enumerate(writes):
    # Runs of one record write are the emptied journal.
    if w[1] and i > first and last_end != w[2]:
        while stored < i and writes[stored][0] < w[0]: put(writes[stored]); stored += 1
        image.seek(w[2]); old = image.read(len(w[3])); put(w)
        lost = files(); tried += 1
        if lost:
            bad += 1
            if bad <= 3: print(f"cut at write {i}: lost {', '.join(lost[:4])}")
        image.seek(w[2]); image.write(old)
    last_end = w[2] + len(w[3]) if w[1] else None
for w in writes[stored:]: put(w)
if lost := files(): print("after the end: lost", lost); bad += 1
print(f"{'FAIL' if bad else 'PASS'}: {tried} power cuts tried, {bad} cost a file its content")
sys.exit(bool(bad))
PY
