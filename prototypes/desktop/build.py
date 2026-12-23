#!/usr/bin/env python3
"""Rebuild the design files in project/ from src/, then index.html, which runs on its own."""
import json
import pathlib

root = pathlib.Path(__file__).parent
src, project, viewer = root / "src", root / "project", root / "viewer"
read = lambda p: p.read_text(encoding="utf-8")

PARTS = ("seed", "calc", "walls", "wx", "defs", "chrome")
for page in sorted(src.glob("*.dc.src")):
    title, body = read(page).split("\n", 1)
    out = read(src / "head.txt").replace("@TITLE@", title) + body
    for part in PARTS:
        out = out.replace(f"@{part.upper()}@\n", read(src / f"{part}.txt"))
    (project / page.name.replace(".src", ".html")).write_text(out, encoding="utf-8")

files = {p.name[: -len(".dc.html")]: read(p) for p in sorted(project.glob("*.dc.html"))}
data = json.dumps(files, ensure_ascii=False).replace("</", "<\\/").replace("<!--", "<\\u0021--")
FONTS = ("https://fonts.googleapis.com/css2?family=Bricolage+Grotesque:wght@400;500;600"
         "&family=Hanken+Grotesk:wght@400;500;600&family=Spline+Sans+Mono:wght@400;500&display=swap")
(root / "index.html").write_text(
    '<!doctype html>\n<html lang="en">\n<meta charset="utf-8">\n'
    '<meta name="viewport" content="width=device-width">\n<title>NexusOS desktop prototype</title>\n'
    f'<link rel="stylesheet" href="{FONTS}">\n<style>{read(project / "nexus.css")}\nbody{{margin:0}}</style>\n'
    '<div id="root"></div>\n'
    f'<script>{read(viewer / "react.production.min.js")}</script>\n'
    f'<script>{read(viewer / "react-dom.production.min.js")}</script>\n'
    f"<script>window.NEXUS_FILES={data}</script>\n<script>{read(viewer / 'viewer.js')}</script>\n</html>\n",
    encoding="utf-8")
print(f"Built {len(files)} screens and index.html")
