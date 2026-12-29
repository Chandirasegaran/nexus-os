# Network boost

Uses two or more internet connections at the same time. Off by default. One
switch, the **Net boost** tile in quick settings, shown only while two usable
connections exist. A metered one counts for this, so that it can be switched on
in the tile's page.

**What can get faster:** several downloads at once, also from one website, by
chance: see the measured numbers below.
**What does not:** a call, a game, and one download by itself: a connection
stays on its line. One large file uses every line only through `nexus-get`
([downloads.md](downloads.md)): from the command line, from a program of ours
that asks for it, or from Firefox in a build with our signed add-on. The page of
the tile says this, and without the add-on the tile itself says "Off · many
files".

## How

Each new connection goes over one of the lines, picked by chance from the
addresses and ports of both ends (the kernel's multipath hash), each line by its
weight. So connections to one website spread too, and it can see two addresses
of this computer. No relay, no address translation, no firewall rules, and the
main routing table is not touched. The root helper adds, and nothing else:

| Priority | Rule | For |
|---|---|---|
| 30000 | `lookup main suppress_prefixlength 0` | every route there is, except the default |
| 30001 | `from <a line's address> lookup 22000+interface` | a running connection stays on its line |
| 30002 | `to <private, link-local, multicast> lookup main` | local devices go as before |
| 30003 | `iif lo lookup 21000` | this computer's new traffic, shared by a multipath default |

While Boost shares, `net.ipv4.fib_multipath_hash_policy` is 1; the value found
before is put back. `iif lo` keeps the hotspot's devices, containers and virtual
machines on the usual line. Code: `crates/nexus-system/src/boost.rs` (what and
which), `boost_speed.rs` (how much, and which line stopped answering),
`daemon/boost.rs` (the only part that runs `ip`).

## Shared by speed

Every 3 s the helper reads what each line has received
(`/sys/class/net/<if>/statistics/rx_bytes`).

- The estimate of a line's speed rises fast (time constant 3 s) and falls slowly
  (60 s), and only while the line carries something (32 kB/s or more). A quiet
  line keeps it. A counter that goes back, or a new interface, starts over.
- An idle line with a low estimate recovers slowly, up to half of the best
  line's, so that one slow server does not mark a line as slow for good.
- A line is measured once its estimate has reached 1 Mbit/s. Until every shared
  line is measured, all get the same share.
- Score = estimate × (1 − 0.5 × how full the line is now). The best line weighs
  16, the others in proportion, never under 4, so that a wrong estimate puts
  itself right. New weights are written only when one differs by 3 or more, or
  the set of lines changes.

Only new connections follow the weights; a running one never moves.

## A line that stops answering

A line can stop passing anything on while it stays up. The helper opens no
internet connection to find this out (its service may only use local and netlink
sockets). It reads `/proc/net/tcp`: for each line's address it counts the
**different servers** that leave a connection waiting (a connection being made
that was already asked again, or sent data that was sent again twice). Addresses
at home do not count.

Two or more such servers while the line received under 5 kB/s is suspicious, and
NetworkManager is asked for its check at once. Twice in a row, the line is left
out for 60 s. It keeps its own table and rule, so nothing running is moved, and
it takes part again only if NetworkManager still says it has the internet. When
one other line is left, table 21000 sends every new connection over it, also
when the silent line is the one with the usual default route. The tile then says
"None in use", as nothing is shared.

One server that does not answer never takes a line out.

## Which connections

Ethernet, Wi-Fi, Bluetooth or modem that NetworkManager has activated, with an
IPv4 gateway and **full** connectivity. Two with the same gateway and subnet
count once: most likely one router, which gains nothing. Two different routers
that both use 192.168.1.1 are therefore not joined either.

A **metered** connection (said or guessed by NetworkManager) is left out until
the person switches it on in the page, where its switch starts off beside "May
use up mobile data". The choice is kept in the settings: `[boost] off` lists what
was switched off, `[boost] metered` the metered connections that were switched
on. The helper decides too, as a connection can become metered while Boost is on:
it then takes no new connections, and what runs on it stays.

## A phone's data and battery

A line counts as a phone when it is metered, a phone on a cable (the USB network
drivers), Bluetooth, a modem, or has an iPhone hotspot's address (in
172.20.10.0/28, prefix 28). While a phone takes part, NetworkManager is asked
for its connectivity check every 2 minutes instead of 15 s. In either case the
check is left out when every shared line has received 100 kB or more since the
last one was due. A line that looks silent is checked at once all the same.

The helper asks NetworkManager for its check as a whole, so it also looks at a
metered connection that is switched off.

## Undone

| When | What happens |
|---|---|
| Switched off | Sharing stops at once. Rules 30000 to 30002 stay up to 10 minutes, so that what runs on the second line finishes, then go |
| Fewer than two connections with internet are left | The same; it does not switch itself on again |
| A connection is gone | Its rule goes at once |
| A connection becomes metered, or is switched off in the page | It takes no new connections; its rule stays for what runs on it |
| Fewer than two are chosen | Boost stays on and shares nothing; the tile says "Choose two" |
| A VPN, or any other program's policy rule, or a default route over a tunnel | All of ours goes at once, and it cannot be switched on |
| Sleep | All goes; it stays off |
| The helper stops or is killed | `ExecStopPost=… clean` removes all; a new helper cleans first too |
| Restart | Rules and `/run/nexus-system/boost` do not survive it |

The helper looks every 3 s while it has rules. A failure that neither
NetworkManager's check nor waiting connections show is not seen.

## What keeps working

- **VPN:** never shared; see above. A VPN that starts later adds its rules
  before ours, so it wins from the first moment.
- **Firewall:** no rule is added or changed; it applies to every line as before.
- **Hotspot and tethering out:** forwarded traffic is not shared.
- **Captive portals:** a line with a sign-in page is not "full", so it is left
  out. NetworkManager's own check is bound to its interface and still works.
- **Metered:** used only when switched on.
- **DNS:** unchanged. Servers of one line are on its subnet or asked through its
  interface, which both still decide the route.
- **An older desktop** (still running after an update) asks with the old method,
  `SetBoost`; metered connections are then never used.
- **IPv6:** not touched, and **not shared**. A website reached over IPv6 uses the
  usual line.

## Not built

Differences from [PLAN.md](PLAN.md): a download of one file is split only as
[downloads.md](downloads.md) says (not for Chrome, and in Firefox only with the
signed add-on), no choice by lowest delay, no nftables marks,
no live speed per line, no speed limits, no game mode, no IPv6 sharing, no
switch to allow a VPN.

## Known limits

- **What comes from home counts too.** A big copy from a computer in the same
  home is received on the line's interface, so that line can look faster for a
  while. The smallest weight bounds what this costs the others.
- **The estimate is what was carried, not what is possible.** A line that only
  carried a slow stream looks slow until it has had more to do.
- **A silent line needs traffic to be noticed:** two different servers waiting
  on it. A download that only receives sends nothing again, and only shows it
  when new connections are made. After 60 s the line is tried again; if it is
  still dead, what starts then waits until it is left out again.
- **Only IPv4 sockets** (`/proc/net/tcp`) are counted; a program that reaches
  IPv4 servers through an IPv6 socket is not seen. QUIC and other UDP neither.
- Two waiting addresses can belong to one dead website, and a torrent program
  often waits for many computers that are gone. With a quiet line that is enough
  to leave it out for a minute. When this happens to every line at once, nothing
  is shared for that time, and all goes over the usual one.

## Choices made

- **Routing rules only.** The plan had nftables marks and "the network with the
  most free speed". Rules need no address translation, firewall change or
  connection tracking, and are easy to take out. The price: which line a
  connection gets is still chance, only weighted.
- **No probes of our own.** The root helper stays unable to open an internet
  socket.
- **10 minutes of grace** after switching off, so that a download on the second
  line is not cut. So "off" does not undo everything at once. VPN, sleep and a
  dead helper do, and can break what runs on that line.
- **IPv6 is left alone.** It works as before and is not shared.

## Measured

`tools/dev/boost-netns.sh` on 28 December 2026, as root in a throwaway virtual
machine (Ubuntu 24.04, kernel 6.18, iproute2 6.1): the real helper and kernel, a
fake NetworkManager and polkit, simulated lines of 50 and 30 Mbit/s, 20
downloads of 4 MB at once from 20 addresses. Without Boost: 47 to 48 Mbit/s (one
run 34). Mbit/s of all downloads together, until the last one ends; five batches
one after another with a short pause, after a few downloads from which to learn.

Shared by speed, with the weights the batch started with (line 1 / line 2):

| Run | Weights | Batches |
|---|---|---|
| 1 | 16 / 8 to 12 | 68, 63, 71, 52, 52 |
| 2 | 16 / 9 or 10 | 71, 63, 71, 73, 73 |
| 3 | 16 / 10 | 71, 73, 63, 57, 60 |
| 4 | 16 / 9 to 12 | 63, 63, 57, 59, 63 |
| 5 | 16 / 10 or 11 | 73, 73, 57, 63, 68 |
| 6 | 16 / 9 or 10 | 63, 52, 63, 60, 59 |

The same five batches with the code before the weights (commit 9bc6ddf, equal
shares), same machine and day:

| Run | Batches |
|---|---|
| 1 | 41, 59, 52, 63, 63 |
| 2 | 57, 63, 71, 73, 63 |
| 3 | 52, 52, 71, 52, 44 |
| 4 | 71, 63, 71, 57, 44 |
| 5 | 38, 63, 52, 44, 71 |

Mean 64 with weights (30 batches, 52 to 73), 58 without (25 batches, 38 to 73).
The plan asks for 64 (80 % of both lines): **reached by 11 batches of 30**, and
6 of 25 before. No run had all five at 64, so the script's own check of this
fails. The weights are right, but which line each of 20 connections gets is
still chance: with 9 of the 20 on the slower line the batch already ends at 63.
The first batch, before anything is learned, gave 41 to 73.

With both lines at 50 Mbit/s the weights were 14 to 16 of 16. With one line
passing nothing on (line 2, then line 1), a batch started 15 s later went over
the other line alone and finished, in all six runs.

`tools/dev/boost-three.sh`, the same day and machine, three lines of 10 Mbit/s,
forty downloads kept going, the third a metered phone that was allowed:

| Switched on | Together |
|---|---|
| Boost off | 10.0 Mbit/s |
| Line 1 | 10.0 Mbit/s |
| Lines 1 and 2 | 20.0 Mbit/s |
| Lines 1, 2 and 3 | 30.0 Mbit/s |
| One single file, all three on | 9.6 Mbit/s |

The code before gave the same. Few downloads gain less: each goes over one line,
and which one is chance.

## Tested, and not

- Unit tests of the choice, the plan, the speed estimate, the weights, silent
  lines and the reading of `/proc/net/tcp`.
- `tools/dev/smoke/boost.sh`: tile, page and the real helper against a fake
  NetworkManager, polkit and `ip`. With the sharing by speed only its parts
  without a window have been run, by hand; the pages have not been looked at
  since.
- The kernel, as above: also a metered line, the old method, a killed helper.
- Not measured: two dead servers on a working line, the check's two minutes with
  a phone, an upload on a line that dies, IPv6, a VPN, the firewall, hotspot, DNS.
- Not tested on a real computer: two real lines, Wi-Fi with a phone, an iPhone's
  hotspot, sleep, a real VPN, a real NetworkManager's connectivity check, how
  much a quiet home network sends to an idle line.
- The root code of the first version was read line by line on 26 December 2026
  by the Claude that joined it, not by the one that wrote it. No person has
  reviewed it, nor the sharing by speed.

## A note on where it was built

The project's build script sends a copy of the working tree, uncommitted changes
included (not `.git`), to another computer of the maintainer's over SSH and
builds and tests there. During this work that happened without the author of the
change having expected it: a build and its test then ran on different machines
and the test found no program. Check where a run happens (`(on the laptop)` in
its output) before relying on files it leaves behind.

