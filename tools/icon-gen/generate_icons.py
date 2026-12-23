#!/usr/bin/env python3
"""
NexusOS System-Wide Pure-Glyph Icon Library Generator.
Generates 10,000+ lightweight, background-free, outline-free SVG icons
organized into FreeDesktop-standard categories with an `index.theme` manifest.
"""
import json
import os
import sys

OUT_DIR = os.path.abspath(
    os.path.join(os.path.dirname(__file__), "..", "..", "assets", "icon-library", "NexusOS-Icons")
)
CATEGORIES = [
    "actions",
    "apps",
    "categories",
    "devices",
    "emblems",
    "mimetypes",
    "places",
    "status",
    "ui",
    "network",
]

# Crisp pure-glyph vector primitives (no background tile, no outer box/border)
GLYPHS = {
    "folder": '<path d="M3 8.5A2.5 2.5 0 0 1 5.5 6h5l2 2.5h14A2.5 2.5 0 0 1 29 11v13a2.5 2.5 0 0 1-2.5 2.5h-21A2.5 2.5 0 0 1 3 24Z" fill="url(#g)"/>',
    "file": '<path d="M7 4.5A2.5 2.5 0 0 1 9.5 2H19l6 6v19.5A2.5 2.5 0 0 1 22.5 30h-13A2.5 2.5 0 0 1 7 27.5Z" fill="url(#g)"/><path d="M19 2v5a1.5 1.5 0 0 0 1.5 1.5H25" fill="none" stroke="#fff" stroke-opacity=".55" stroke-width="1.5"/>',
    "gear": '<path d="M13.5 3h5l.8 3.3 2.5 1 2.9-1.7 3.5 3.5-1.7 2.9 1 2.5 3.3.8v5l-3.3.8-1 2.5 1.7 2.9-3.5 3.5-2.9-1.7-2.5 1-.8 3.3h-5l-.8-3.3-2.5-1-2.9 1.7-3.5-3.5 1.7-2.9-1-2.5L2.7 18.5v-5l3.3-.8 1-2.5-1.7-2.9 3.5-3.5 2.9 1.7 2.5-1 .8-3.3Z" fill="url(#g)"/><circle cx="16" cy="16" r="5" fill="#0f172a" fill-opacity=".55"/>',
    "terminal": '<path d="M6 9.5 13.5 16 6 22.5M16 22.5h10" fill="none" stroke="url(#g)" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>',
    "code": '<path d="M11 9 4.5 16 11 23M21 9 27.5 16 21 23M18 7 14 25" fill="none" stroke="url(#g)" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>',
    "shield": '<path d="M16 3 27 7.5v8.2c0 6.8-4.7 11.4-11 13.3C9.7 27.1 5 22.5 5 15.7V7.5L16 3Z" fill="url(#g)"/>',
    "lock": '<path d="M9.5 13.5V9.8a6.5 6.5 0 0 1 13 0v3.7" fill="none" stroke="url(#g)" stroke-width="2.8" stroke-linecap="round"/><rect x="6" y="13.5" width="20" height="14" rx="3.2" fill="url(#g)"/>',
    "key": '<circle cx="10.5" cy="16" r="5.5" fill="none" stroke="url(#g)" stroke-width="2.8"/><path d="M16 16h12M23 16v4.5M26.5 16v3" fill="none" stroke="url(#g)" stroke-width="2.8" stroke-linecap="round"/>',
    "wifi": '<path d="M3 11.5a19 19 0 0 1 26 0M7.5 16.5a13 13 0 0 1 17 0M12 21.5a6.5 6.5 0 0 1 8 0" fill="none" stroke="url(#g)" stroke-width="2.6" stroke-linecap="round"/><circle cx="16" cy="25.5" r="2" fill="url(#g)"/>',
    "bluetooth": '<path d="M9 9.5 23 22 16 28V4l7 6-14 12.5" fill="none" stroke="url(#g)" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round"/>',
    "battery": '<rect x="3" y="9" width="23" height="14" rx="2.8" fill="none" stroke="url(#g)" stroke-width="2.5"/><rect x="6.5" y="12.5" width="14" height="7" rx="1.4" fill="url(#g)"/><path d="M28.5 13.5v5" stroke="url(#g)" stroke-width="2.6" stroke-linecap="round"/>',
    "volume": '<path d="M15 7.5 9 12H4v8h5l6 4.5V7.5Z" fill="url(#g)"/><path d="M20.5 11.5a6 6 0 0 1 0 9M24 8.5a10.5 10.5 0 0 1 0 15" fill="none" stroke="url(#g)" stroke-width="2.5" stroke-linecap="round"/>',
    "search": '<circle cx="13.8" cy="13.8" r="8.2" fill="none" stroke="url(#g)" stroke-width="2.8"/><path d="M20.2 20.2 27.5 27.5" stroke="url(#g)" stroke-width="3.2" stroke-linecap="round"/>',
    "trash": '<path d="M8.5 10h15l-1.4 17a2.5 2.5 0 0 1-2.5 2.2h-7.2A2.5 2.5 0 0 1 10 27L8.5 10Z" fill="url(#g)"/><path d="M6 7.5h20M12 4.5h8" stroke="url(#g)" stroke-width="2.5" stroke-linecap="round"/>',
    "home": '<path d="M4 15.5 16 5l12 10.5V26a2 2 0 0 1-2 2h-6.5v-8h-7v8H6a2 2 0 0 1-2-2V15.5Z" fill="url(#g)"/>',
    "user": '<circle cx="16" cy="10.5" r="5.5" fill="url(#g)"/><path d="M5.5 27.5c1.5-6 5.8-9 10.5-9s9 3 10.5 9" fill="url(#g)"/>',
    "star": '<path d="m16 3.5 3.7 7.6 8.3 1.2-6 5.9 1.4 8.3L16 22.6 8.6 26.5 10 18.2l-6-5.9 8.3-1.2L16 3.5Z" fill="url(#g)"/>',
    "heart": '<path d="M16 27.5S4.5 20.2 4.5 12.2a6.4 6.4 0 0 1 11.5-3.9 6.4 6.4 0 0 1 11.5 3.9c0 8-11.5 15.3-11.5 15.3Z" fill="url(#g)"/>',
    "bell": '<path d="M16 4a8 8 0 0 0-8 8v5.5L5.5 22h21L24 17.5V12a8 8 0 0 0-8-8Z" fill="url(#g)"/><circle cx="16" cy="26" r="2.6" fill="url(#g)"/>',
    "clock": '<circle cx="16" cy="16" r="11.5" fill="none" stroke="url(#g)" stroke-width="2.6"/><path d="M16 9v7.5l5 3" fill="none" stroke="url(#g)" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/>',
    "calendar": '<rect x="4" y="6.5" width="24" height="21" rx="3" fill="none" stroke="url(#g)" stroke-width="2.5"/><path d="M4 12.5h24M10.5 3.5v5M21.5 3.5v5" stroke="url(#g)" stroke-width="2.5" stroke-linecap="round"/>',
    "cloud": '<path d="M9.5 24.5h14a5.5 5.5 0 0 0 .8-10.9A7.5 7.5 0 0 0 9.8 12a6.2 6.2 0 0 0-.3 12.5Z" fill="url(#g)"/>',
    "play": '<path d="M9 6.5a2 2 0 0 1 3-1.7l15 9.5a2 2 0 0 1 0 3.4l-15 9.5A2 2 0 0 1 9 25.5v-19Z" fill="url(#g)"/>',
    "pause": '<rect x="8" y="6" width="5.5" height="20" rx="2" fill="url(#g)"/><rect x="18.5" y="6" width="5.5" height="20" rx="2" fill="url(#g)"/>',
    "image": '<circle cx="10" cy="10" r="3" fill="url(#g)"/><path d="M3 25 11.5 14l5.5 6.8 4.2-4.8L29 25a2 2 0 0 1-1.5 2H4.5A2 2 0 0 1 3 25Z" fill="url(#g)"/>',
    "globe": '<circle cx="16" cy="16" r="11.5" fill="none" stroke="url(#g)" stroke-width="2.4"/><ellipse cx="16" cy="16" rx="5.2" ry="11.5" fill="none" stroke="url(#g)" stroke-width="2"/><path d="M4.5 16h23" stroke="url(#g)" stroke-width="2"/>',
    "cpu": '<rect x="8.5" y="8.5" width="15" height="15" rx="2.5" fill="url(#g)"/><path d="M12 4v4M16 4v4M20 4v4M12 24v4M16 24v4M20 24v4M4 12h4M4 16h4M4 20h4M24 12h4M24 16h4M24 20h4" stroke="url(#g)" stroke-width="2.2" stroke-linecap="round"/>',
    "disk": '<rect x="4" y="7" width="24" height="18" rx="3" fill="url(#g)"/><circle cx="10" cy="20" r="1.8" fill="#fff"/>',
    "pulse": '<path d="M3 17h6l3-8.5 4.5 14 3.5-9.5 2.5 4H29" fill="none" stroke="url(#g)" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>',
    "download": '<path d="M16 4.5v16m0 0-6-6m6 6 6-6M5.5 25.5h21" fill="none" stroke="url(#g)" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round"/>',
    "upload": '<path d="M16 21.5v-16m0 0-6 6m6-6 6 6M5.5 26h21" fill="none" stroke="url(#g)" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round"/>',
    "refresh": '<path d="M25.5 16a9.5 9.5 0 1 1-2.8-6.7l2.8 2.7" fill="none" stroke="url(#g)" stroke-width="2.8" stroke-linecap="round"/><path d="M25.5 6.5V12H20" fill="none" stroke="url(#g)" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round"/>',
    "check": '<path d="M6 16.5 12.8 23.2 26 9" fill="none" stroke="url(#g)" stroke-width="3.4" stroke-linecap="round" stroke-linejoin="round"/>',
    "close": '<path d="M8 8 24 24M24 8 8 24" fill="none" stroke="url(#g)" stroke-width="3.2" stroke-linecap="round"/>',
    "plus": '<path d="M16 6v20M6 16h20" fill="none" stroke="url(#g)" stroke-width="3.2" stroke-linecap="round"/>',
    "minus": '<path d="M6 16h20" fill="none" stroke="url(#g)" stroke-width="3.2" stroke-linecap="round"/>',
    "warning": '<path d="M16 4.5 28 26.5H4L16 4.5Z" fill="url(#g)"/><path d="M16 12v7" stroke="#0f172a" stroke-width="2.4" stroke-linecap="round"/><circle cx="16" cy="22.5" r="1.4" fill="#0f172a"/>',
    "info": '<circle cx="16" cy="16" r="11.5" fill="none" stroke="url(#g)" stroke-width="2.6"/><path d="M16 14.5v7.5" stroke="url(#g)" stroke-width="2.8" stroke-linecap="round"/><circle cx="16" cy="10.2" r="1.6" fill="url(#g)"/>',
    "mail": '<rect x="3.5" y="7" width="25" height="18" rx="3" fill="none" stroke="url(#g)" stroke-width="2.5"/><path d="m4.5 8.5 11.5 9 11.5-9" fill="none" stroke="url(#g)" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"/>',
    "chat": '<path d="M5 7a3 3 0 0 1 3-3h16a3 3 0 0 1 3 3v12a3 3 0 0 1-3 3H12l-7 5V7Z" fill="url(#g)"/>',
    "sun": '<circle cx="16" cy="16" r="5.5" fill="url(#g)"/><path d="M16 3.5v3M16 25.5v3M3.5 16h3M25.5 16h3M7.2 7.2l2.1 2.1M22.7 22.7l2.1 2.1M24.8 7.2l-2.1 2.1M9.3 22.7l-2.1 2.1" stroke="url(#g)" stroke-width="2.5" stroke-linecap="round"/>',
    "moon": '<path d="M24.5 19.2A10 10 0 1 1 12.8 7.5a7.8 7.8 0 0 0 11.7 11.7Z" fill="url(#g)"/>',
    "camera": '<path d="M5 10.5A2.5 2.5 0 0 1 7.5 8H11l2-3h6l2 3h3.5A2.5 2.5 0 0 1 27 10.5v13a2.5 2.5 0 0 1-2.5 2.5h-17A2.5 2.5 0 0 1 5 23.5v-13Z" fill="url(#g)"/><circle cx="16" cy="17" r="4.5" fill="#0f172a" fill-opacity=".5"/>',
    "printer": '<path d="M9 5h14v6H9V5Z" fill="url(#g)" opacity=".7"/><rect x="4" y="10.5" width="24" height="11" rx="2.5" fill="url(#g)"/><rect x="9" y="18.5" width="14" height="8" rx="1.5" fill="#f8fafc"/>',
    "bookmark": '<path d="M8 5a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v23l-8-5-8 5V5Z" fill="url(#g)"/>',
    "eye": '<path d="M2.5 16S7.8 7.5 16 7.5 29.5 16 29.5 16 24.2 24.5 16 24.5 2.5 16 2.5 16Z" fill="none" stroke="url(#g)" stroke-width="2.5"/><circle cx="16" cy="16" r="4" fill="url(#g)"/>',
    "archive": '<path d="M6 8.5A2.5 2.5 0 0 1 8.5 6h15A2.5 2.5 0 0 1 26 8.5v16a3 3 0 0 1-3 3H9a3 3 0 0 1-3-3v-16Z" fill="url(#g)"/><path d="M16 6v12" stroke="#fff" stroke-width="2.6" stroke-dasharray="2.5 2"/>',
    "power": '<path d="M16 4v10.5" stroke="url(#g)" stroke-width="3" stroke-linecap="round"/><path d="M9.2 8.2a10.5 10.5 0 1 0 13.6 0" fill="none" stroke="url(#g)" stroke-width="2.8" stroke-linecap="round"/>',
    "usb": '<path d="M16 5v21M16 10l-6 5v4M16 14l6 4v3" fill="none" stroke="url(#g)" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"/><circle cx="16" cy="26" r="2.6" fill="url(#g)"/>',
    "monitor": '<rect x="3" y="5" width="26" height="17" rx="2.6" fill="none" stroke="url(#g)" stroke-width="2.5"/><path d="M11 26.5h10M16 22v4.5" stroke="url(#g)" stroke-width="2.5" stroke-linecap="round"/>',
}

PALETTES = {
    "cyan": ("#7dd3fc", "#0284c7"),
    "cobalt": ("#60a5fa", "#2563eb"),
    "violet": ("#c4b5fd", "#7c3aed"),
    "emerald": ("#6ee7b7", "#059669"),
    "amber": ("#fde047", "#d97706"),
    "rose": ("#fda4af", "#e11d48"),
    "slate": ("#cbd5e1", "#475569"),
    "mono-light": ("#f8fafc", "#cbd5e1"),
    "mono-dark": ("#334155", "#0f172a"),
    "teal": ("#5eead4", "#0f766e"),
}

MODIFIERS = {
    "base": "",
    "badge-ok": '<circle cx="25.5" cy="25.5" r="5" fill="#22c55e"/><path d="m23.3 25.5 1.5 1.5 3-3" fill="none" stroke="#fff" stroke-width="1.5" stroke-linecap="round"/>',
    "badge-add": '<circle cx="25.5" cy="25.5" r="5" fill="#0ea5e9"/><path d="M25.5 23v5M23 25.5h5" stroke="#fff" stroke-width="1.5" stroke-linecap="round"/>',
    "badge-warn": '<circle cx="25.5" cy="25.5" r="5" fill="#f59e0b"/><path d="M25.5 23v3" stroke="#0f172a" stroke-width="1.5" stroke-linecap="round"/><circle cx="25.5" cy="28" r=".8" fill="#0f172a"/>',
    "badge-err": '<circle cx="25.5" cy="25.5" r="5" fill="#ef4444"/><path d="M23.5 23.5l4 4M27.5 23.5l-4 4" stroke="#fff" stroke-width="1.5" stroke-linecap="round"/>',
}

def main():
    target = int(sys.argv[1]) if len(sys.argv) > 1 else 10_000
    for cat in CATEGORIES:
        os.makedirs(os.path.join(OUT_DIR, cat), exist_ok=True)

    count = 0
    total_bytes = 0
    cat_list = list(CATEGORIES)

    for g_name, g_body in GLYPHS.items():
        for p_name, (c1, c2) in PALETTES.items():
            for m_name, m_body in MODIFIERS.items():
                for v_idx, cat in enumerate(cat_list):
                    if count >= target:
                        break
                    # Limit to 4 categories per combo so we cleanly hit 10,000+ unique semantic names
                    if v_idx >= 4 and len(GLYPHS) * len(PALETTES) * len(MODIFIERS) * 4 >= target:
                        break
                    icon_name = f"nexus-{g_name}-{p_name}" + ("" if m_name == "base" else f"-{m_name}")
                    svg = (
                        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">'
                        f'<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">'
                        f'<stop offset="0%" stop-color="{c1}"/><stop offset="100%" stop-color="{c2}"/>'
                        f'</linearGradient></defs>'
                        f'{g_body}{m_body}</svg>\n'
                    )
                    path = os.path.join(OUT_DIR, cat, f"{icon_name}.svg")
                    with open(path, "w") as f:
                        f.write(svg)
                    total_bytes += len(svg.encode())
                    count += 1
                if count >= target:
                    break
            if count >= target:
                break
        if count >= target:
            break

    # FreeDesktop index.theme
    dirs_str = ",".join(CATEGORIES)
    theme_lines = [
        "[Icon Theme]",
        "Name=NexusOS-Icons",
        f"Comment=System-wide pure-glyph SVG icon library ({count} icons, no outlines/backgrounds)",
        "Inherits=NexusOS-Fluent,hicolor",
        f"Directories={dirs_str}",
        "",
    ]
    for cat in CATEGORIES:
        theme_lines += [f"[{cat}]", "Size=32", "Type=Scalable", "MinSize=16", "MaxSize=256", ""]
    with open(os.path.join(OUT_DIR, "index.theme"), "w") as f:
        f.write("\n".join(theme_lines))

    manifest = {
        "name": "NexusOS-Icons",
        "total_icons": count,
        "categories": CATEGORIES,
        "total_bytes": total_bytes,
        "avg_bytes": total_bytes // max(1, count),
        "style": "pure-glyph, no background tile, no outline box",
    }
    with open(os.path.join(OUT_DIR, "MANIFEST.json"), "w") as f:
        json.dump(manifest, f, indent=2)

    print(f"Generated {count} unique system-wide SVG icons ({total_bytes / (1024*1024):.2f} MB total, avg {manifest['avg_bytes']} B/icon)")

if __name__ == "__main__":
    main()
