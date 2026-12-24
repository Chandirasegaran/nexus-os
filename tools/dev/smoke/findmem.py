"""Count how often a text is in a running program's memory (root only)."""
import sys

pid, needle = int(sys.argv[1]), sys.argv[2].encode()
found = 0
with open(f"/proc/{pid}/mem", "rb", 0) as mem:
    for line in open(f"/proc/{pid}/maps"):
        ends, perms = line.split()[:2]
        start, end = (int(x, 16) for x in ends.split("-"))
        if "r" not in perms or end - start > 1 << 29:
            continue
        try:
            mem.seek(start)
            found += mem.read(end - start).count(needle)
        except OSError:
            pass
print(found)
