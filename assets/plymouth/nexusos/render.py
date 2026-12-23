#!/usr/bin/env python3
"""Draw the splash pictures. Needs rsvg-convert. Run from anywhere:
    python3 assets/plymouth/nexusos/render.py
The mark is the Start button of prototypes/desktop: two lines that join, and a
yellow dot. Frame 0 is the dot alone; the lines grow out of it until frame 15."""
import math, os, subprocess

OUT = os.path.dirname(os.path.abspath(__file__))
FRAMES, SIZE = 16, 192
INK, YELLOW = "#DCE9E2", "#F4C430"
DOT = (18.5, 16.0)
LINES = [((5, 7), (14, 7), (14, 16), (27, 16)), ((5, 25), (14, 25), (14, 16), (27, 16))]


def bezier(p, t):
    u = 1 - t
    return tuple(u**3 * p[0][i] + 3 * u * u * t * p[1][i] + 3 * u * t * t * p[2][i] + t**3 * p[3][i] for i in (0, 1))


def png(name, width, height, body, view):
    svg = f'<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="{view}">{body}</svg>'
    subprocess.run(["rsvg-convert", "-o", os.path.join(OUT, name)], input=svg.encode(), check=True)


for n in range(FRAMES):
    grow = n / (FRAMES - 1)
    body = ""
    for line in LINES:
        pts = [bezier(line, i / 200) for i in range(201)]
        near = min(range(201), key=lambda i: math.dist(pts[i], DOT))
        a, b = round(near * (1 - grow)), round(near + (200 - near) * grow)
        if grow > 0:
            d = "M" + " L".join(f"{x:.2f} {y:.2f}" for x, y in pts[a:b + 1])
            body += f'<path d="{d}" fill="none" stroke="{INK}" stroke-width="4" stroke-linecap="round" stroke-linejoin="round"/>'
    radius = 2.0 + 3.0 * grow
    body += f'<circle cx="{DOT[0]}" cy="{DOT[1]}" r="{radius:.2f}" fill="{YELLOW}"/>'
    png(f"frame-{n}.png", SIZE, SIZE, body, "0 0 32 32")

# Disk password prompt: pre-drawn, so the initramfs needs no fonts.
png("prompt.png", 320, 32, f'<text x="160" y="22" text-anchor="middle" font-family="DejaVu Sans" '
    f'font-size="18" fill="{INK}">Disk password</text>', "0 0 320 32")
png("bullet.png", 12, 12, f'<circle cx="6" cy="6" r="5" fill="{YELLOW}"/>', "0 0 12 12")
