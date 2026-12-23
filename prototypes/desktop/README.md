# NexusOS desktop prototype

An interactive design prototype of the NexusOS desktop. It is a design reference and does not use the Rust crates.

Open `index.html` in a browser. It needs no server; only the fonts load from the internet, and system fonts are used without them.

To open one app on its own, add its name: `index.html?c=Settings`. The names are Files, Settings, Calculator, Terminal, Editor, Photos, Music, Calendar, Monitor and Weather.

## What is here

- `index.html`: the whole prototype in one file. Generated.
- `src/`: the source of each screen, plus shared parts such as sample files and default settings.
- `project/`: the Claude Design files. The `.dc.html` files are generated; `nexus.css` (colours and shared styles) and `canvas.json` (artboard layout) are edited by hand.
- `viewer/`: React 18 and a small script that runs the design files outside Claude Design.

After changing `src/` or `nexus.css`, rebuild:

```bash
python3 build.py
```

## Sample data

Wi-Fi, weather, task manager readings, disks and files are made up. Settings are kept in the browser's local storage.

Browsers do not report three- or four-finger trackpad swipes, so the prototype uses two-finger swipes and pinch instead.
