# Network boost

Uses two or more internet connections at the same time. Off by default. One
switch, the **Net boost** tile in quick settings, shown only while two usable
connections exist.

**What gets faster:** several downloads **from different websites** at once.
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

## Tested, and not

- Unit tests of the choice and the plan.
- `tools/dev/smoke/boost.sh`: tile, page and the real helper against a fake
  NetworkManager, polkit and `ip`; pictures in dark and light.
- **Not tested: what the Linux kernel does with these rules.** No throughput was
  measured. `tools/dev/boost-netns.sh` does that and has **never run**; it needs
  rights the build containers do not have.
- Not tested on a real computer: two real lines, Wi-Fi with a phone, sleep,
  a real VPN, IPv6 networks.
