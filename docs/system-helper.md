# The system helper (`org.nexusos.System1`)

The only part of nexus-system that runs as root: `/usr/libexec/nexus-system-helper`,
started by D-Bus as `nexus-system.service`. It leaves 30 s after its last request,
unless a hotspot's firewall rules or Network boost's routing rules are loaded.

The boot menu has a root service of its own, `org.nexusos.Boot1`, from the same
program (`nexus-system-helper boot`) with another unit: see
[boot-menu.md](boot-menu.md).

## Who may call

Every method asks polkit about the program that sent it. "At the screen" means a
logged-in, active, local session. Over SSH, from a cron job or from a session
that was switched away from, every action is refused; there is no password that
opens it (use `sudo` there).

| Method | Does | polkit action `org.nexusos.system.` | At the screen |
|---|---|---|---|
| `ApAdd(parent index)` | second interface `nxap0` on that Wi-Fi station's chip | `hotspot` | yes |
| `ApDel()` | removes `nxap0` | `hotspot` | yes |
| `FirewallUp(index, local, upstream index)` | firewall rules for the running hotspot | `hotspot`, and `hotspot.local-access` when `local` | yes; `local` needs your password |
| `FirewallDown()` | removes those rules | `hotspot` | yes |
| `Block(mac)`, `Unblock(mac)` | cuts a joined device off | `hotspot` | yes |
| `OpenPortFor(peer, protocol, port)`, `ClosePortFor(…)` | lets `peer` reach a port here | `open-port` | yes; only NexusOS's own programs |
| `SetBoost(on, off)` | Network boost ([network-boost.md](network-boost.md)); `off` names connections to leave out. Metered ones are never used | `boost` | yes |
| `SetBoostAllowing(on, off, metered)` | the same; `metered` names the metered connections that may be used | `boost` | yes |
| `RemoteState()`, `RemoteOff()`, `RemoteNetwork(uuid, false)` | reads or takes back [remote access](remote-desktop.md) | `remote-off` | yes |
| `RemoteAllow(name, hash, uuid)`, `RemoteSet(name, hash)`, `RemoteOn()`, `RemoteNetwork(uuid, true)` | switches remote access on, marks a network private | `remote-access` | your password |
| `RemoteAccount()`, `RemoteOpen()` | gives the name and hash; opens port 3389 while the caller is there | `remote-off` | yes; only `nexus-remoted` |
| `SetChargeLimit(percent)` | 80 or 100 | `charge-limit` | yes |
| `SetWake(seconds since 1970)` | wakes the computer from sleep then, for the caller; replaces the caller's earlier one, 0 drops it ([Wake for an alarm](#wake-for-an-alarm)) | `wake` | yes |
| `SetCameraOff`, `SetMicrophoneOff`, `SetLocationOff` with `true` | switches off | `privacy.off` | yes |
| the same with `false` | switches on again | `privacy.on` | your password |

## Checks

- Arguments are numbers: interface indices, six bytes, a percentage, a switch.
  Network boost's lists are at most 32 UUIDs each, checked for their form and
  only compared with NetworkManager's, never put into a command.
  Interface names come from the kernel and are refused if they could mean
  anything inside an nft rule. Commands are run by full path with an empty
  environment.
- `FirewallUp` acts only if nl80211 says the interface is an access point on a
  channel, and NetworkManager says the connection active on it is our profile
  "NexusOS Hotspot", in `ap` mode with a shared address.
- While another user's hotspot is on, `ApAdd` and `FirewallUp` are refused.
- The rules that let traffic through name the interface by index and name, so an
  interface that appears later under the same name is not let in.

## No rule stays behind

- The service watches the kernel and NetworkManager. When the hotspot stops
  being ours, the rules go.
- When the program that asked disappears from the bus and nobody takes the
  hotspot up again within 30 s (a restarted desktop does), the hotspot is ended
  and the rules go.
- `ExecStopPost=… clean` removes them however the service ends, killed included,
  and it cleans again when it starts.
- nftables rules do not survive a reboot.

## Opened ports

`OpenPortFor` is for casting. `peer` is one address
of a private network, or `private` for all private networks; `protocol` is `tcp`
or `udp`; the port is 1024 or higher; at most 16 are open. The caller's program
must be `/usr/libexec/nexus-castd`. The rule goes
into the system firewall's `input` chain and goes away on `ClosePortFor`, when
the caller leaves the bus, and when the service stops. While a port is open the
service stays. Reloading `nftables.service` removes the rule too.

The remote desktop's port is apart from these: see
[remote-desktop.md](remote-desktop.md). Its account and switch are in
`/var/lib/nexus/remote`.

## The privacy switches

What is off is a file in `/var/lib/nexus/privacy` (root writes, all read), so it
holds after a restart. `72-nexus-privacy.rules` refuses devices plugged in later.

- **Camera.** USB webcams: the video interfaces are de-authorized, so programs
  that already have the camera open lose it at once. Other cameras: the driver
  is taken off the device and the device nodes get mode 000. A program that
  still holds a node is closed.
- **Microphone.** Capture devices (`/dev/snd/pcm*c`) get mode 000 and lose the
  user's access; playback goes on. The kernel cannot take an open device away, so
  a program still holding one after 1.5 s is closed. This can be the sound
  server, which systemd starts again.
- **Location.** GeoClue is stopped and its unit does not start.

## Limits

- A program that runs as root ignores all of this.
- The microphone of a Bluetooth headset is not an ALSA device. The desktop mutes
  its PipeWire sources; a program talking to the headset by its own Bluetooth
  socket is not stopped.
- A network camera, or a phone used as a camera over the network, is not a
  camera of this computer.
- Without GeoClue a program can still guess the place from the internet address
  or from the names of nearby Wi-Fi networks.
- Cameras on Intel's IPU (some new laptops) are handled by taking the driver off;
  this has not been tried on such hardware.
- Any program of the person at the screen can start a hotspot, block a device or
  switch something off: these are things that person may do without a password.
  It cannot open this computer to the hotspot or switch a device on again
  without the password.
- On the card itself (no second interface), there are a few milliseconds between
  the hotspot ending and the rules going. The rules name that interface.

## Charge limit

`SetChargeLimit` writes only these, found by the helper itself:
`/sys/class/power_supply/BAT*/charge_control_end_threshold`, or, where no battery
has one, Lenovo's `/sys/bus/platform/drivers/ideapad_acpi/*/conservation_mode`
(1 for 80 %). The choice is kept in `/var/lib/nexus/power/charge-limit` and set
again after a start (`nexus-charge.service`, and udev rules for a battery or a
maker's driver that appears late; nothing waits for hardware at start-up). The row in Settings > Power shows only where one of the two
files exists. Tried with pretend sysfs folders only, not on a laptop.

## Wake for an alarm

`SetWake` takes a time in the future and at most 8 days away, or 0. The helper
keeps nothing: it makes a transient system timer,
`nexus-wake-<uid>-<time>-<n>.timer`, with `WakeSystem=yes`, and stops the
caller's older ones. The timer runs `/bin/true`; waking is all it is for.

- systemd and the kernel hold the time (`CLOCK_REALTIME_ALARM`). Just before
  sleep the kernel sets the hardware clock's alarm by the time still to go, so
  it does not matter that our hardware clock is in local time, and a new time
  zone or daylight saving move nothing.
- The kernel keeps this apart from `/sys/class/rtc/rtc0/wakealarm`, so
  `rtcwake` and systemd's suspend-then-hibernate keep their own alarms, and the
  earliest one wakes.
- A switched-off computer is not started: the hardware clock is written only on
  the way to sleep, and the timer is gone after a restart.
- One for each user. With two users signed in the computer wakes for whichever
  is earlier. The timer is `PartOf=user@<uid>.service`: signing out drops it.
- It is gone once it has run.

## Keyboard light

Levels go through logind's `SetBrightness`, no root. Only `auto` needs the
helper: `SetKeyboardAuto(on)` writes 1 or 0 to
`/sys/class/leds/*::kbd_backlight/als_enabled` (action `keyboard-light`, no
password). Drivers without that file have no auto step (Lenovo's `ideapad_acpi`
in current kernels: its Fn+Space auto mode is the firmware's own). Changes made
by firmware keys are seen through `brightness_hw_changed` and shown on screen.
Tried in unit tests only, not on a laptop.

## Lights in the mute keys

Many laptops have a light in the microphone or the speaker key, and Linux lets it
follow one sound card only, or nothing. Here it follows what the person hears and
says: the default microphone and the default output (`crates/nexus-system/src/lights.rs`).

- Every light named `*::micmute` or `*::mute` is used, on any laptop. No light, no call.
- A light that Linux already keeps right (it follows the sound card's own mute
  switch, `audio-micmute`) is left alone: some keyboards light the key by
  themselves and go dark when the trigger is taken away. Only when it does not
  show the wanted state within 0.25 s is it taken over.
- Our part is the same for every maker, but Linux must have a driver for the
  light. Debian's kernel 7.3 was compared with the kernel's source: the drivers
  for HP (in the sound driver, by model), ThinkPad, Dell, Asus,
  Huawei and MSI are in it. Two are left out: the one for newer Lenovo
  laptops (`lenovo_wmi_hotkey_utilities`), so there was no light at all, and the
  part of Dell's for models with a microphone switch in hardware
  (`DELL_WMI_PRIVACY`), which cannot be added beside Dell's own driver, only
  instead of it, and has not been. The Lenovo one is shipped as source in `/usr/src/nexusos-lights-1.0` and built by DKMS. With
  Secure Boot on it loads only once DKMS's own key is enrolled; otherwise the
  light stays off.
- `SetMicrophoneLight` and `SetSpeakerLight` take only on or off (action
  `mute-light`: the person at the screen, no password).
- Taking a light remembers its kernel trigger in `/run/nexus-system/lights`; it is
  given back when the helper ends. While somebody is signed in, the desktop takes
  it again at once, also after a crash of the helper.

Tried in a virtual machine with three pretend lights, two sound cards and real key
presses: mute, unmute, another default microphone, nine quick presses, helper
stopped and killed, signed out, and a call by a stranger, which is refused. A light
of another name stays alone. Not yet seen on a real laptop.
