# The test pictures of the `photos` scenario. Run inside the test container.
import os, struct, subprocess, sys

out = sys.argv[1]
os.makedirs(out, exist_ok=True)


def convert(*args):
    subprocess.run(["convert", *args], check=True)


def exif(path, orientation):
    """Put a small EXIF block into a JPEG: turn, camera and date."""
    make, model, taken = b"Nexus\0", b"Nexus One\0", b"2025:03:14 09:26:53\0"
    entry = lambda tag, kind, count, value: struct.pack("<HHII", tag, kind, count, value)
    first = 8 + 2 + 4 * 12 + 4
    sub = first + len(make) + len(model)
    tiff = b"II*\0" + struct.pack("<I", 8) + struct.pack("<H", 4)
    tiff += entry(0x010F, 2, len(make), first) + entry(0x0110, 2, len(model), first + len(make))
    tiff += entry(0x0112, 3, 1, orientation) + entry(0x8769, 4, 1, sub)
    tiff += struct.pack("<I", 0) + make + model
    tiff += struct.pack("<H", 1) + entry(0x9003, 2, len(taken), sub + 2 + 12 + 4)
    tiff += struct.pack("<I", 0) + taken
    block = b"Exif\0\0" + tiff
    data = open(path, "rb").read()
    head = b"\xff\xe1" + struct.pack(">H", len(block) + 2)
    open(path, "wb").write(data[:2] + head + block + data[2:])


os.chdir(out)
convert("-size", "400x300", "xc:#c02020", "a1.png")
# Stored 200x100, blue left and green right; shown turned: blue on top.
convert("-size", "100x100", "xc:#2040c0", "xc:#20a040", "+append", "-quality", "95", "a2.jpg")
exif("a2.jpg", 6)
convert("-delay", "30", "-size", "120x90", "xc:red", "xc:blue", "-loop", "0", "a3.gif")
open("a4.svg", "w").write(
    '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="48">'
    '<rect width="64" height="48" fill="#8040c0"/></svg>'
)
convert("-size", "300x200", "xc:#e0a000", "a5.bmp")
convert("-size", "300x200", "xc:#008080", "a6.tiff")
convert("-size", "300x200", "xc:#606060", "a7.webp")
open("z-broken.jpg", "wb").write(b"\xff\xd8\xff\xe0 not really a picture at all")
# A small file that claims to be enormous.
import zlib

chunk = lambda name, body: struct.pack(">I", len(body)) + name + body + struct.pack(">I", zlib.crc32(name + body))
header = struct.pack(">IIBBBBB", 100000, 100000, 8, 2, 0, 0, 0)
open("../huge.png", "wb").write(
    b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(b"\0" * 64)) + chunk(b"IEND", b"")
)
