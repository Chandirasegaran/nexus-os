# Large downloads

One large file comes over every network that [Network boost](network-boost.md)
shares, so it can be close to the sum of them. `nexus-get` does it, running as
the person, never as root.

**Firefox takes part only in a build that was given our add-on signed by
Mozilla** ([below](#signing-the-add-on)). There is no signed file yet, so no
released NexusOS has the add-on, and there is no menu entry or window that a
person would come across: nothing about it is shown.

## Who uses it

| | |
|---|---|
| Firefox | Our add-on hands a large download over, and the window "Downloads" shows it |
| Command line | `nexus-get URL [-o PATH]`: progress on the screen, the file's name at the end, Ctrl+C removes what was written |
| Programs of ours | `nexus_get::Download::start(request, options, nexus_get::lines::system(), notify)`, with pause, resume, cancel and a status. appd and the updater do **not** use it yet |

## How

Every request is made by `/usr/bin/curl`, so it gets Debian's security fixes and
knows proxies, certificates and HTTP/2.

1. The first request asks for one byte. It tells the size, whether the server
   gives parts (206 with a right `Content-Range`) and a validator: a strong
   `ETag`, or else `Last-Modified`.
2. The lines are those the root helper marks in `/run/nexus-system/boost`, each
   with its IPv4 address from NetworkManager. curl is bound to that address, and
   Boost's rule `from <address>` sends it over that line. A metered line takes
   part only as Boost's choice allows, which the mark reflects.
3. Two requests run on each line. One that has nothing to do takes half of what
   is left of the part that will take longest; when that is too little to halve
   (under 4 MB each), a much quicker line takes all of it. So the faster line
   carries more, and the slow one does not hold up the end.
4. Parts are written in place into `<name>.part` beside the target, which gets
   its name only when every byte is there. A file that is there is never
   replaced: `name (1).iso`.

| When | What happens |
|---|---|
| Boost off, or one line | One plain stream |
| The server gives no parts, or no validator | One plain download |
| A part is not what was promised: 200, another range, size or validator, 416, packed | The parts are thrown away and one plain download starts from zero |
| A line brings nothing for 8 s (12 s before its first byte), or fails | Its part goes to the others; the line is asked again after 2, 4, 8, 16, then 30 s |
| A line answers with an error status five times | It is left out of this download |
| No line ever got through, but the usual way did (IPv6 only, a server at home) | It comes the usual way |
| Not one byte for 5 minutes | It fails, and the `.part` is removed |
| Pause | Requests stop. Going on keeps what is there, if the server gives parts; a plain download starts again, and the window says so |
| Lines come or go (looked at every 3 s) | Parts move with them |

Names come from Firefox, else `Content-Disposition`, else the address. They lose
folders (`/`, `\`), leading dots, control characters and the characters that
turn writing around, and are cut to 200 bytes. Free space is checked first.

## The window

One row for each download: name, percent, speed, the lines that carry it, Pause
or Go on, Cancel, Open folder. The window's title starts with the percent, so
the task bar shows it. It is drawn only when something changed. Closing it
during a download asks first; minimizing lets the downloads go on. One window
runs, and the host of the add-on starts it when needed. It is not in the menu.

## The add-on

`apps/nexus-get/firefox`: one background script, no page.

A download is handed over when all of this holds: a `GET` over http or https
that the add-on itself saw, answered with 200 and at least 50 MB, not in a
private window, not for "Open with", and Boost shares two lines now.

**Firefox's download is never lost:**

1. Firefox goes on downloading while the add-on asks the host.
2. `nexus-get` asks the server itself. It refuses when the server gives no
   parts, gives another size (a sign-in page, a link that works once), is not
   reached by the lines, or the file would go into a hidden folder. Then
   nothing changes.
3. Only when it says it has begun does the add-on cancel Firefox's download.
   The file does not get its name before that.
4. If `nexus-get` then fails, or its window dies, the add-on starts the download
   again in Firefox. If the person cancels it in the window, it does not.

So a few MB are fetched twice at the start. If Firefox is closed after step 3,
`nexus-get` finishes by itself, and a failure then is only shown in the window.

The host is `nexus-get --firefox`, started through `/usr/libexec/nexus-get-firefox`
because a host's manifest takes no arguments. It allows only our add-on's id.
Messages are JSON of at most 256 kB. It passes a job to the window over a socket
in `$XDG_RUNTIME_DIR`, which only the person can open.

## Privacy

- The add-on takes what Firefox itself sent with that request: `Cookie`,
  `Authorization`, `Referer`, `User-Agent`, `Accept-Language`. So container tabs
  and cookie partitions are right. It holds them in memory for at most 5 minutes,
  only for answers of 50 MB and more, and sends them only after the host says
  Boost shares two lines.
- curl gets the address, headers, range and line on its standard input, never in
  its arguments, which other users can read. A value with a line break or NUL is
  refused. Its environment is emptied but for the proxy and certificate
  variables, and no `.curlrc` is read.
- Redirects are followed one at a time. Cookie, authorization and referrer go
  only to the server (scheme, host and port) they were for.
- Nothing is logged: no address, cookie or header. Nothing of them is written to
  disk. After a restart of the computer no download is resumed.
- Every server sees as many addresses of this computer as there are lines. A
  server that ties a sign-in to one address refuses the other line, which is
  then left out.
- With `nexus-get URL` on a command line, the address is in that program's own
  arguments, as with any such program.

## The package

`tools/iso/build-bins.sh` always builds `nexus-get`. The add-on is added only
with `NEXUS_FIREFOX_ADDON` (checked by `tools/addon/firefox.sh`):

| File | For |
|---|---|
| `/usr/share/nexus/firefox/nexus-get@nexusos.org.xpi` | the add-on |
| `/usr/libexec/nexus-get-firefox`, `/usr/lib/mozilla/native-messaging-hosts/org.nexusos.get.json` | its host |
| `/usr/share/nexusos/defaults/policies.json`, put into `/etc/firefox/policies/` by `postinst` | Firefox installs it (`normal_installed`: it can be switched off) |

A `policies.json` that someone wrote is kept, and then Firefox does not get the
add-on. A later package without the add-on removes our policy. With a policy
Firefox says it is managed by an organization. Firefox's signature check is
never changed.

## Signing the add-on

Release Firefox takes only add-ons that Mozilla signed. Once, and again after
every change of `apps/nexus-get/firefox`:

1. Raise `version` in `apps/nexus-get/firefox/manifest.json` (Mozilla signs a
   version once), and commit.
2. `tools/addon/pack.sh /tmp/nexus-get.xpi`
3. Sign in at <https://addons.mozilla.org/developers/>, "Submit a New Add-on",
   choose **On your own** (not listed in Mozilla's store), upload the file.
   Mozilla checks it and offers the signed `.xpi` for download. With an API key
   from the same site, `web-ext sign --channel unlisted` does the same.
4. Build with it: `NEXUS_FIREFOX_ADDON=/path/to/signed.xpi tools/iso/build-bins.sh …`

The build stops if the file is not signed or holds other code than the
repository. Keep the signed file where the release is made, not in the
repository. The id `nexus-get@nexusos.org` must not change once it is signed.

Mozilla's rules count what goes to a native program as data that is sent. The
manifest says `authenticationInfo` and `browsingActivity`. Read their add-on
policies before submitting; a reviewer may ask for a question to the person
before the first hand-over, which is not built.

## Measured

28 December 2026, `tools/dev/get-netns.sh`, as root in a throwaway virtual
machine (Ubuntu 24.04, curl 8.5): the real helper, kernel and curl, a fake
NetworkManager and polkit, simulated lines of 50 and 30 Mbit/s without delay or
loss, one file of 120 MB. The script was run twice; every run is here.

| | First | Second |
|---|---|---|
| Boost off | 47 Mbit/s | 47 Mbit/s |
| Five downloads | 73, 74, 74, 74, 75 | 74, 74, 74, 74, 72 |
| Line 1 / line 2 carried | 77 to 80 / 45 to 47 MB | 76 to 79 / 46 to 48 MB |
| Line 2 pulled after 4 s | 53 Mbit/s, 18.0 s | 53 Mbit/s, 18.0 s |
| Line 2 silently dead after 4 s | 53 Mbit/s, 18.0 s | 54 Mbit/s, 17.9 s |

The goal was 68 (85 % of both lines). Every file was the same as the server's,
and nothing but it was left in the folder.

The window: first picture after 59 ms, 12 MB (PSS), in `tools/dev/smoke/get.sh`
on a virtual screen.

## Tested, and not

- `cargo test -p nexus-get`: the engine against a server of its own on the
  loopback, with two addresses of it as lines: parts, no parts, wrong parts, a
  changed file, short answers, 416, redirects and cookies, sign-in by cookie,
  lines that stall, are silent or refuse, both dead and back, pause, cancel,
  names, no space, quoting. Every file is compared byte for byte.
- `node --test apps/nexus-get/firefox-test/background.test.js`: the add-on's
  decisions against a stand-in for Firefox. No check runs it by itself.
- `tools/dev/smoke/get.sh`: the window (dark and light), the host and the
  hand-over, then the add-on in Firefox ESR.
- The add-on in Firefox ESR, on GitHub, 29 December 2026: a 60 MB file behind a
  sign-in cookie came over both lines and was the same as the server's, a small
  file stayed with Firefox, and without the host Firefox downloaded it itself.
- **Never tried:** release Firefox with the signed file, the policy that installs
  it, the package's `postinst`.
- Not tried: two real lines, delay and loss, HTTP/2 and HTTPS servers, a proxy,
  a real sign-in site, a full disk in the middle, sleep, NTFS or FAT folders.

## Limits

- A download that Firefox is started with, or that begins in its first seconds,
  stays with Firefox: it does not tell add-ons about those yet.
- Chrome and other browsers: not built.
- Downloads by `POST`, from a page's own memory (`blob:`, `data:`), in private
  windows, or saved in a way the add-on cannot see stay with Firefox.
- Cookies set during a redirect are not carried (command line and library; the
  add-on hands over the last address).
- A download that was handed over is in the window "Downloads", not in
  Firefox's own list.
- A `.part` file stays behind if `nexus-get` is killed or the power goes.
