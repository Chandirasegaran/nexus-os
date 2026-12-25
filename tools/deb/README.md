# The `nexusos` package

One package holds all of NexusOS's own files. The ISO installs it, and an
installed 0.1.0 takes it by hand:

    sudo apt install ./nexusos-0.1.1.deb

then restart. Build it with `tools/deb/build.sh --bins DIR --out DIR2`.

A power cut while it installs: run the same command again (or
`sudo dpkg --configure -a` if it was already unpacked). Changed settings wait in
`/var/lib/nexusos/kept` until they are back and on the disk. `tools/deb/test.sh`
cuts the takeover at each step and checks this.

| File | What |
|---|---|
| `stage.sh` | the one list of what the package holds |
| `image-only` | overlay files that stay out of it |
| `preinst`, `postinst`, `postrm` | take over 0.1.0, settle other packages' files |
| `test.sh` | the takeover, cut short at each step |
| `md5-0.1.0`, `units-0.1.0` | what 0.1.0 shipped, to tell a changed setting from an old file |

## The update source

The package brings the public keys (`distro/keys`), the source
(`etc/apt/sources.list.d/nexusos.sources`), the pin that lets only our own
package names in (`etc/apt/preferences.d/nexusos`) and the mirror list
(`usr/share/nexusos/apt/mirrors.list`). The signing key never enters this
repository. `repo.sh` makes and signs an index; `tools/release.sh` publishes it.
See docs/upgrades.md.
