"""Files of every kind for the test of Files: `files-kinds.py TYPES LOOKS FONT`.

TYPES holds one file for each picture, LOOKS holds files that have a preview.
"""
import io, shutil, struct, subprocess, sys, zipfile
from pathlib import Path

types, looks, font = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
types.mkdir(parents=True)
looks.mkdir(parents=True)
for name in """a.deb a.rpm a.zip a.tar.gz a.7z a.rar a.AppImage setup.exe app.apk debian.iso
vm.qcow2 report.docx table.xlsx talk.odp novel.mobi drawing.odg song.wma list.m3u film.srt
page.html data.json app.conf cache.sqlite run.log server.pem movie.torrent day.ics who.vcf
mail.eml link.desktop image.sha256 old.bak part.stl script.sh main.rs thing.qzx""".split():
    (types / name).write_bytes(b"\0\1\2\3")
(types / "nothing").write_bytes(b"")
(types / "noending").write_bytes(b"\x89PNG\r\n\x1a\n" + b"\0" * 8)


def convert(*args):
    subprocess.run(["convert", *map(str, args)], check=True)


convert("-size", "320x200", "gradient:red-blue", looks / "picture.png")
convert("-size", "200x300", "gradient:green-yellow", looks / "scan.tiff")
convert("-size", "240x160", "plasma:", looks / "wrong.txt.jpg")
(looks / "wrong.txt.jpg").rename(looks / "really-a-jpeg.txt")
(looks / "drawing.svg").write_text(
    '<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64">'
    '<circle cx="32" cy="32" r="28" fill="teal"/></svg>')
(looks / "notes.txt").write_text("Shopping list\n\tmilk\n\tbread < butter & jam\nTamil: தமிழ்\n" * 4)
(looks / "script.py").write_text("import sys\n\ndef main():\n    print(sys.argv)\n")
shutil.copy(font, looks / "letters.ttf")

jpeg = io.BytesIO()
convert("-size", "300x200", "gradient:orange-purple", looks / "cover.jpg")
cover = (looks / "cover.jpg").read_bytes()
(looks / "cover.jpg").unlink()

# A camera raw file: a TIFF header that says "turned", with a JPEG inside.
(looks / "camera.cr2").write_bytes(
    b"II*\0" + struct.pack("<IHHHIII", 8, 1, 0x0112, 3, 1, 6, 0) + cover)

# A song with a cover in an ID3 tag, then a few frames of silence.
frame = b"\0image/jpeg\0\3\0" + cover
apic = b"APIC" + struct.pack(">I", len(frame)) + b"\0\0" + frame
n = len(apic)
size = bytes(((n >> s) & 0x7F) for s in (21, 14, 7, 0))
(looks / "song.mp3").write_bytes(
    b"ID3\3\0\0" + size + apic + (b"\xff\xfb\x90\x00" + b"\0" * 413) * 20)

with zipfile.ZipFile(looks / "book.epub", "w") as z:
    z.writestr("mimetype", "application/epub+zip")
    z.writestr("META-INF/container.xml",
               '<container><rootfiles><rootfile full-path="OPS/book.opf"/></rootfiles></container>')
    z.writestr("OPS/book.opf",
               '<package><manifest><item id="c" properties="cover-image" href="c.jpg"/></manifest></package>')
    z.writestr("OPS/c.jpg", cover)

# These three are drawn by programs of the system. The test puts stand-ins for
# them in place, so only the way to them and back is tried here.
(looks / "paper.pdf").write_bytes(b"%PDF-1.4\n")
(looks / "film.mp4").write_bytes(b"\0\0\0\x20ftypisom" + b"\0" * 64)
(looks / "photo.heic").write_bytes(b"\0\0\0\x20ftypheic" + b"\0" * 64)
