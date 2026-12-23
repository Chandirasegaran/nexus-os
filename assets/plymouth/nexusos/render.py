#!/usr/bin/env python3
"""Draw the logo files and the splash pictures. Needs rsvg-convert, fontTools
and our fonts. Run from anywhere:
    python3 assets/plymouth/nexusos/render.py
The mark is the Power ring: a ring open at the top right, with a yellow dot in
the opening. ring-0 is the dot alone. The ring fills clockwise until ring-60.
frame-15.png is the same as ring-60, for the hand-over in nexus-comp."""
import math, os, subprocess

OUT = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.dirname(os.path.dirname(OUT))
FRAMES, SIZE = 61, 192
INK, YELLOW, GREEN = "#DCE9E2", "#F4C430", "#153A30"
# In a 32 unit square. The whole mark is 26.3 units wide: nexus-comp's boot
# animation relies on that (DRAWN_WIDTH in render/intro.rs).
CENTRE, RADIUS, WIDTH = 16.0, 11.09, 4.16
DOT, DOT_RADIUS = (24.32, 7.68), 3.8


def ring(grow, ink):
    """The ring from the right end, clockwise; `grow` from 0 to 1."""
    if grow <= 0:
        return ""
    angle = math.radians(270 * grow)
    x, y = CENTRE + RADIUS * math.cos(angle), CENTRE + RADIUS * math.sin(angle)
    large = 1 if grow > 2 / 3 else 0
    return (f'<path d="M{CENTRE + RADIUS:.2f} {CENTRE:.2f}A{RADIUS} {RADIUS} 0 {large} 1 {x:.2f} {y:.2f}" '
            f'fill="none" stroke="{ink}" stroke-width="{WIDTH}" stroke-linecap="round"/>')


def dot(colour=YELLOW):
    return f'<circle cx="{DOT[0]}" cy="{DOT[1]}" r="{DOT_RADIUS}" fill="{colour}"/>'


def png(name, width, height, body, view):
    svg = f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="{view}">{body}</svg>'
    subprocess.run(["rsvg-convert", "-o", os.path.join(OUT, name)], input=svg.encode(), check=True)


def write(path, view, body):
    with open(os.path.join(ASSETS, path), "w") as f:
        f.write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view}">\n  {body}\n</svg>\n')


def wordmark(ink, x, baseline, size):
    """"NexusOS" as shapes, so the logo needs no font."""
    from fontTools.pens.svgPathPen import SVGPathPen
    from fontTools.pens.transformPen import TransformPen
    from fontTools.ttLib import TTFont
    from fontTools.varLib.instancer import instantiateVariableFont

    folder = os.path.join(ASSETS, "fonts", "hanken-grotesk")
    file = next(f for f in sorted(os.listdir(folder)) if f.endswith(".ttf") and "Italic" not in f)
    font = instantiateVariableFont(TTFont(os.path.join(folder, file)), {"wght": 650})
    glyphs, names, scale = font.getGlyphSet(), font.getBestCmap(), size / font["head"].unitsPerEm
    pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.2f}".rstrip("0").rstrip("."))
    for letter in "NexusOS":
        glyph = glyphs[names[ord(letter)]]
        glyph.draw(TransformPen(pen, (scale, 0, 0, -scale, x, baseline)))
        x += glyph.width * scale - 0.01 * size
    return f'<path d="{pen.getCommands()}" fill="{ink}"/>', x


for name, ink in (("mark-on-dark", INK), ("mark-on-light", GREEN)):
    write(f"logo/{name}.svg", "0 0 32 32", ring(1, ink) + dot())
write("logo/mark-one-colour.svg", "0 0 32 32", ring(1, "currentColor") + dot("currentColor"))
write("logo/app-icon.svg", "0 0 64 64",
      f'<rect width="64" height="64" rx="15" fill="{GREEN}"/><g transform="translate(10 10) scale(1.375)">'
      f'{ring(1, INK)}{dot()}</g>')
for name, ink in (("logo-on-dark", INK), ("logo-on-light", GREEN)):
    word, end = wordmark(ink, 38, 23.2, 21)
    write(f"logo/{name}.svg", f"0 0 {end + 3:.1f} 32", ring(1, ink) + dot() + word)
write("icons/apps/start.svg", "0 0 32 32", ring(1, INK) + dot())

for n in range(FRAMES):
    png(f"ring-{n}.png", SIZE, SIZE, ring(n / (FRAMES - 1), INK) + dot(), "0 0 32 32")
png("frame-15.png", SIZE, SIZE, ring(1, INK) + dot(), "0 0 32 32")

# Disk password prompt: pre-drawn, so the initramfs needs no fonts.
png("prompt.png", 320, 32, f'<text x="160" y="22" text-anchor="middle" font-family="Hanken Grotesk" '
    f'font-size="18" fill="{INK}">Disk password</text>', "0 0 320 32")
png("bullet.png", 12, 12, f'<circle cx="6" cy="6" r="5" fill="{YELLOW}"/>', "0 0 12 12")
