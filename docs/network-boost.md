# Network boost

Uses two or more internet connections at the same time. Off by default. One
switch, the **Net boost** tile in quick settings, shown only while two usable
connections exist.

**What can get faster:** several downloads **from different websites** at once,
by chance: see the measured numbers below.
**What does not:** one download, or many from the same website, a call, a game.
The page of the tile says this.

## How

Each new connection to a server goes over one of the lines, picked by the
server's address, so one website always sees the same address. No relay, no
address translation, no firewall rules, and the main routing table is not
touched. The root helper adds, and nothing else:

| Priority | Rule | For |
|---|---|---|
| 30000 | `lookup main suppress_prefixlength 0` | every route there is, except the default |
| 30001 | `to <private, link-local, multicast> lookup main` | local devices go as before |
| 30002 | `from <a line's address> lookup 22000+interface` | a running connection stays on its line |
| 30003 | `iif lo lookup 21000` | this computer's new traffic, shared by a multipath default |

`iif lo` keeps the hotspot's devices, containers and virtual machines on the
usual line. Code: `crates/nexus-system/src/boost.rs` (what and which),
`daemon/boost.rs` (the only part that runs `ip`).

## Which connections

Ethernet, Wi-Fi, Bluetooth or modem that NetworkManager has activated, with an
IPv4 gateway, **full** connectivity and not metered (said or guessed). Two with
the same gateway and subnet count once: most likely one router, which gains
nothing. Two different routers that both use 192.168.1.1 are therefore not
joined either.

## Undone

| When | What happens |
|---|---|
| Switched off | Sharing stops at once. Rules 30000 to 30002 stay up to 10 minutes, so that what runs on the second line finishes, then go |
| A line loses the internet, or fewer than two are left | The same; it does not switch itself on again. A line that is gone or metered loses its rules at once |
| A VPN, or any other program's policy rule, or a default route over a tunnel | All of ours goes at once, and it cannot be switched on |
| Sleep | All goes; it stays off |
| The helper stops or is killed | `ExecStopPost=… clean` removes all; a new helper cleans first too |
| Restart | Rules and `/run/nexus-system/boost` do not survive it |

The helper looks every 3 s while it has rules, and has NetworkManager check
connectivity every 15 s. A line that stops answering without going down can
take new connections with it until the check has seen it: likely well under a
minute, not measured. A failure NetworkManager does not see is not seen at all.

## What keeps working

- **VPN:** never shared; see above. A VPN that starts later adds its rules
  before ours, so it wins from the first moment.
- **Firewall:** no rule is added or changed; it applies to every line as before.
- **Hotspot and tethering out:** forwarded traffic is not shared.
- **Captive portals:** a line with a sign-in page is not "full", so it is left
  out. NetworkManager's own check is bound to its interface and still works.
- **Metered:** never used.
- **DNS:** unchanged. Servers of one line are on its subnet or asked through its
  interface, which both still decide the route.
- **IPv6:** not touched, and **not shared**. A website reached over IPv6 uses the
  usual line.

## Not built

Differences from [PLAN.md](PLAN.md): no split download of one file (needs a
browser add-on and `nexus-get`), no choice by free speed or lowest delay (lines
get equal shares, so a slow line can hold some downloads back), no nftables
marks, no live speed per line, no switch to allow phone data or a VPN.

## Choices made

- **Routing rules only.** The plan had nftables marks and "the network with the
  most free speed". Rules need no address translation, firewall change or
  connection tracking, and are easy to take out. The price is in the numbers
  below: lines get equal chances whatever their speed.
- **10 minutes of grace** after switching off, so that a download on the second
  line is not cut. So "off" does not undo everything at once. VPN, sleep and a
  dead helper do, and can break what runs on that line.
- **IPv6 is left alone.** It works as before and is not shared.

## Measured

`tools/dev/boost-vm.py` runs `tools/dev/boost-netns.sh` in a throwaway virtual
machine (live 0.1.1 ISO, no network card; kernel 7.3.8+deb13, iproute2 6.15):
the real helper and real kernel, a fake NetworkManager and polkit, simulated
lines of 50 and 30 Mbit/s, 20 downloads of 8 MB at once from 20 addresses.
26 December 2026, five runs, each a new machine:

| Run | Without | With Boost | Line 1 / line 2 carried | Addresses on 1 / 2 |
|---|---|---|---|---|
| 1 | 48 | **44** | 58 / 108 MB | 7 / 13 |
| 2 | 48 | **52** | 75 / 92 MB | 9 / 11 |
| 3 | 48 | **68** | 117 / 50 MB | 14 / 6 |
| 4 | 48 | **64** | 92 / 75 MB | 11 / 9 |
| 5 | 48 | **48** | 66 / 100 MB | 8 / 12 |

Mbit/s of all downloads together, until the last one ends. Mean with Boost 55.
The plan asks for 64 (80 % of both lines): **reached in 2 runs of 5.** When the
slow line gets many addresses, it finishes last and Boost gains nothing or
loses. Weighting the lines by speed is not built.

In the runs the script printed them (4 and 5): downloads running at switch-off
finished; new downloads worked after line 2 dropped; a line without internet or
metered was refused; after a killed helper and `clean`, rules and routes were as
before. Runs 1 to 3 ran the same steps without a failure message.

## Tested, and not

- Unit tests of the choice and the plan.
- `tools/dev/smoke/boost.sh`: tile, page and the real helper against a fake
  NetworkManager, polkit and `ip`; pictures in dark and light.
- The kernel, as above. Not measured: downloads cut in the middle by a dropped
  line, a silently dead line, IPv6, a VPN, the firewall, hotspot, DNS.
- Not tested on a real computer: two real lines, Wi-Fi with a phone, sleep,
  a real VPN, IPv6 networks.
- The root code was read line by line on 26 December 2026 by the Claude that
  joined it, not by the one that wrote it. No person has reviewed it yet.

## A note on where it was built

The project's build script sends a copy of the working tree, uncommitted changes
included (not `.git`), to another computer of the maintainer's over SSH and
builds and tests there. During this work that happened without the author of the
change having expected it: a build and its test then ran on different machines
and the test found no program. Check where a run happens (`(on the laptop)` in
its output) before relying on files it leaves behind.

## Three equal lines

`tools/dev/boost-three.sh` makes three virtual Ethernet lines of 10 Mbit/s each,
closed off from any real network, and switches them on one by one while forty
downloads keep going. Measured on 26 December 2026 on kernel 7.3, over ten
seconds each:

| Switched on | Together |
|---|---|
| Boost off | 10.0 Mbit/s |
| Line 1 | 10.0 Mbit/s |
| Lines 1 and 2 | 20.0 Mbit/s |
| Lines 1, 2 and 3 | 30.0 Mbit/s |
| One single file, all three on | 9.6 Mbit/s |

Few downloads gain less: each goes over one line, and which one is chance.

## Unequal lines

Every line gets the same number of new connections on average, however fast it
is. Over 50 and 30 Mbit/s, 20 downloads as one batch reached 41 to 64 Mbit/s in
the runs of 26 December 2026, against 48 without Boost: the batch ends when the
slower line is done, and chance may give that one too many. Open: give a faster
line more connections, once its real speed can be told from what runs over it.
