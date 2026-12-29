# Remote desktop: others connect to this computer

Another computer sees the signed-in desktop and uses it over RDP. Off by
default. (Connecting *from* this computer is the app in `apps/nexus-remote`.)

## Using it

Settings, System, Remote desktop.

1. **Name and password**: a name and a password of their own, at least 10
   characters, or **Make one** (shown once). Never the PIN. Saving asks for your
   account password and turns it on.
2. **Networks**: the network in use is marked as private with it, if none in use
   is yet: others on it can connect. On another network later the page says
   "Nobody can connect yet" and has **Allow**; until then the firewall stays closed.
3. On the other computer use any Remote Desktop program (Windows, Android,
   iPhone, Mac, FreeRDP, our app) with the address, name and password shown.
   The first time it shows a certificate: compare its fingerprint with the one
   in Settings.

While somebody is connected the top bar shows a mark; it says from where and has
**Disconnect**. Over the internet, use a VPN. Do not forward port 3389 on a
router.

## How it works

| Part | Runs as | Does |
|---|---|---|
| `nexus-remoted` | the signed-in user | the RDP server; only while on |
| `nexus-comp` | the user | starts it, gives it the picture, takes its input |
| `org.nexusos.System1` | root | keeps the account and the switch, opens the port |

- `nexus-comp` starts `nexus-remoted` at sign-in, or when Settings turns it on,
  with one end of a socket pair (`NEXUS_REMOTE_FD`). Picture and input go only
  over it (`nexus-ipc`, `remote.rs`): not through screenshots or a Wayland
  protocol, so no other program can ask for them.
- The primary screen is drawn once more, off screen, while somebody is
  connected. Only changed parts are read back and sent, and the next picture
  waits until the last was passed on. Nothing changes, nothing is sent.
- Exit 0 means switched off. After anything else it is started again, with a
  growing wait.

## Security

- **Network Level Authentication over TLS only** (`HYBRID`, `HYBRID_EX`). Old
  RDP security and TLS without NLA are refused while the protocol is agreed.
  Without a Kerberos set-up this is NTLM inside TLS.
- **Who is listened to:** private IPv4, unique local and link-local IPv6, and
  this computer. One connection at a time; a second is turned away.
- **Wrong passwords:** waits of 2, 4, 8 and 16 s, the fifth locks sign-in for
  15 minutes, with a notice each time. Sign-ins broken off before an answer are
  not wrong passwords (a client looking at the certificate does that), but 20 of
  them lock too. The count is in `$XDG_RUNTIME_DIR/nexus-remoted.guard`, so
  starting the program again does not clear it; signing out does.
- **Firewall:** port 3389 is opened by the helper only while a
  `nexus-remoted` (checked by its path) is on the bus, only on the interfaces of
  connections marked private, and only for private sender addresses. It closes
  when switched off, at sign-out, when the program dies and when the helper ends.
- **Polkit:** switching on, a new password and marking a network ask for your
  password (`org.nexusos.system.remote-access`). The password window takes the
  PIN too once the password was used since start-up, as everywhere. Switching
  off and unmarking ask nothing.
- No logger is set up in `nexus-remoted` (IronRDP would write credentials at
  debug level), and it cannot be traced or dumped.

### What a remote person can see and do

The same as you, on the primary screen, except:

| State here | Picture there | Input from there |
|---|---|---|
| Desktop | the desktop | yes |
| Locked | the lock screen only | the lock screen only |
| Password window (`nexus-ask`) open | black | dropped |
| Another session or console in front | unchanged since before | dropped |
| Login screen (greeter) | no server runs | none |

Unlocking from there unlocks this screen too: it is one session. The lock
screen's power and network buttons work from there. Text consoles cannot be
switched from there.

## What is kept where

| What | Where | Who reads |
|---|---|---|
| Name, NT hash of the password, private networks | `/var/lib/nexus/remote/<uid>` | root, 0600 |
| "On" | `/var/lib/nexus/remote/<uid>.on` (empty) | everyone |
| Certificate, key (RSA 3072, made by `openssl` at first use), fingerprint | `~/.config/nexusos/remote/` | key 0600 |

The password itself is not kept. NLA cannot work with a salted password hash:
the server needs the password or its **NT hash** (MD4, unsalted). Who holds the
hash can sign in with it, so it is stored for root alone and given only to
`nexus-remoted` of that account. Other programs of yours cannot replace it
without your password.

During a sign-in the client hands over the password itself (that is how CredSSP
works); it passes through the memory of `nexus-remoted`, where the RDP libraries
do not wipe every copy.

## Clipboard, keys, mouse

- Text is copied both ways while connected, up to 128 KiB, not while locked or
  behind the password window.
- Keys are sent by their place on the board, so this computer's layout applies
  (Win+Space switches it). Characters sent as such are typed if the current
  layout has them. Win keys and the wheel work.
- The picture has this screen's size; the other program scales it. Changing
  this screen's scale while somebody is connected draws the whole picture
  again at the new scale, as it does for a shared screen or window
  (`tools/dev/smoke/share-scale.sh`). Not yet tried in a real call at 125 %.

## The server library

`ironrdp-server` 0.15.0, MIT OR Apache-2.0, from Devolutions, the same release
as our client's crates. It calls itself an extendable skeleton for custom
servers. It pulls `reqwest` (for Kerberos, which we do not use) into the build.

## Limits

- No sound: later. No pictures or files on the clipboard, no shared folders.
- Primary screen only; the other side cannot change its size.
- Signing in when nobody is signed in: later.
- Only the account that is signed in; there is no list of users.
- If the screens go off while connected and idle, the picture stands until input.
- An HDR screen sends whole pictures.
- Addresses outside the private ranges are refused, also a VPN's such as
  Tailscale's 100.64.0.0/10.
- A marked Ethernet profile covers whatever network is on that cable.
- Somebody on the network can keep the one connection busy for 20 s at a time,
  or lock sign-in by failing on purpose.

## Tests

`tools/dev/smoke/remote-desktop.sh` and `remote-desktop-refusals.sh`: the real
window manager, server and root helper, with our client and FreeRDP; polkit,
NetworkManager and nft are stand-ins. `tools/iso/login_test.py remote` does it
in a virtual machine with the real ones and FreeRDP. The switch in Settings is clicked with the
stand-in polkit. Build and run:

```sh
SMOKE_CRATES="nexus-remoted nexus-remote nexus-system nexus-lock nexus-settings" \
    tools/dev/smoke.sh remote-desktop remote-desktop-refusals
```

Not tried: Settings with the real password window (the real `polkitd` takes no
agent in a container, which has no login session), a real computer and network, Windows, Android, iPhone and Mac clients, the password window during a session,
another session in front, several screens, HDR, a screen with scaling.
