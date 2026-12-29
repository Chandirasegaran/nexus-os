# Face unlock

Built for 0.1.2. It is there only in a build that was given the two models (see
"The models"); any other build shows no row, sign or button and does not start
`nexus-faced`. It is off until a user sets it up.

**What has been tried:** the whole flow with a made-up camera and model, and the
two real models on empty pictures, noise and a face drawn by arithmetic. The lamp of one infrared
camera was tried. **No face of a person has been tried**, so nothing is known
about how well it knows people or how well it refuses a photo. How far away it
works (see "Distance") is worked out, not measured. It is not
certified and gets its own security review (phase 6 of `PLAN.md`).

## Parts

| Part | Runs as | Job |
|---|---|---|
| `nexus-faced` | `_nexus-face`, socket-activated, fenced in by its unit | Camera, model, face data, limits |
| `pam_nexus_face.so` | in the caller | Asks for yes or no; sees no picture |
| `nexus-auth`, `face.rs` | | The words on the socket, used by all callers |
| `tools/dev/face-standin` | tests only | Made-up camera and model |

`/run/nexus-faced.sock`: a request is its words, each ended by NUL, then a line
end. Who asks is read from the socket. A user reaches their own account, root
any, the login screen may only ask `offer`. `verify NAME admin` is for root (the
password window's PAM) alone. Closing the connection stops the camera. The
service takes no arguments and ends after three idle minutes.

## The camera and its lamp

"Get started" lists every camera with its name and shows live what the chosen
one sees, with one sentence ("Come closer", "Too dark", "This camera sees you well").
Nothing is learned before "Use this camera". Ordinary cameras are listed too, so
that nobody looks for them, and cannot be taken.

Many infrared cameras keep their lamp off until they are told: Windows does that
through a Microsoft extension of USB video (unit `0f3f95dc-2632-4c4e-92c9-a04782f43bc8`,
control 6, "face authentication"). `lamp.rs` finds the unit in the camera's USB
description, asks for a lamp that goes on and off with every picture, and puts
the old setting back afterwards. Without this the picture stays black: this was
"Too dark" on a Lenovo Yoga Slim 7 (14IMH9). The unit and its values were read
on that laptop, and the lamp then lit every second picture.

"Too dark" looks at the brightest tenth of the picture, not at all of it: a face
in a dark room fills only a part.

## Limits

- **Infrared only.** A camera counts when it is hardware (on USB, PCI, I2C or
  the platform bus) and offers grey pictures and nothing else; only the `GREY`
  form is read. A camera made by software, such as v4l2loopback, never counts. Ordinary webcams are refused:
  Settings says "Needs an infrared camera: a photo could fool an ordinary one."
  With no camera at all, nothing is shown.
- **Lamp on and off.** Pictures are taken in pairs. The face must get more light
  with the lamp on (see "Distance" for how much), 1.8 times what the background
  gets, and its middle 1.12 times what its edge gets. A screen adds nothing;
  paper that is lit like its surroundings or evenly is refused. A camera whose
  lamp never goes off is refused. **These numbers are guesses** and must be
  measured on real cameras. A shaped mask would pass, a curved print might, and
  so might a flat print (see "Weak points").
- **Exactly one face** in the whole picture, accepted in two pairs one after the
  other, or three for a face smaller than a close one.
- **Three failures**, then the password only, until the password is used again.
  The count is written before the camera opens. "Nobody there", "too dark", a
  face too far away and a camera fault do not count.
- **The keyring.** A face at the login screen also opens the keyring, once the
  password was used since start-up ([login-lock.md](login-lock.md#the-keyring-after-a-pin-or-a-face)).
  Somebody who fools the camera gets the saved passwords too.
- **The password first after start-up.** `nexus-authd` tells the service (verb
  `since`, for `_nexus-face` alone) when the password was last used. A PIN does
  not count, nor the setting that allows a PIN at start. A locked password means
  no face either.
- **Administrator actions:** off until switched on (with the password). Even
  then the password window only shows a button, "Use face unlock": it never
  looks by itself. Never for `sudo`, SSH or the text console.
- **Set-up takes the password**, in the password window, which offers neither
  PIN nor finger for it. The permission belongs to that one connection.
- **The model files** are used only when they have the published size and
  SHA-256, are ordinary files, and only root could have written them or their
  folder. They are read and summed again before every load, and what is run is
  the bytes that were summed. Otherwise face unlock is off, Settings says "The
  face recognition files are damaged. Reinstall NexusOS to repair them." and the
  journal names the file.
- **Loaded for one look**, or one set-up, and freed after it. A failure to load
  costs no try.
- **A missing or broken service** is a no. On the lock screen face unlock is a
  conversation of its own beside the password; at login and in the password
  window it is a line that is ignored unless it succeeds.

## Distance

It first worked only at 30 to 40 cm: a face had to fill 0.22 of the picture's
width (141 of 640 pixels, about 43 cm for a 15 cm face and a camera of 77
degrees), and the lamp had to add 30 whatever the distance.

| | Rule |
|---|---|
| Least size | 72 pixels wide in the camera's picture |
| A "close" face | 0.22 of the picture's width or more: judged as before |
| Light the lamp adds, close | at least 30 of 255 |
| Smaller | at least 30 x (width / close width) squared, never under 8; at most 200 x the same square |
| Pairs accepted in a row | 2 when close, 3 when smaller |

- **72 pixels.** The recogniser compares pictures of 112x112 with the eyes 35
  pixels apart. A face 72 wide has them about 30 apart, so it is enlarged by a
  fifth at most. On a 640 pixel camera of 75 to 80 degrees that is about 80 cm.
  A camera of 340 pixels gains nothing: there 72 pixels is as close as before.
- **The square.** The lamp's light falls with the square of the distance. The
  floor of 8 is there for noise: light is counted only where the lit picture is
  brighter, so noise alone adds about 3 (for a noise of 5 in each picture, a
  guess), however many pixels there are.
- **The most.** A smaller face that is brighter than any face at that size is
  something nearer than it looks, such as the photo on an identity card held
  before the camera. It stops only a bright one.
- **Finding a small face.** Where the whole picture shows no face of 96 pixels,
  the middle half is looked at again, enlarged two times. The score a face needs
  is the same. Faces of the first look are never taken away, so somebody at the
  edge still makes it two.
- **Dark.** A face far away fills less than the brightest tenth of the picture,
  so a small face that passes the lamp test is not "Too dark".
- **A wall close behind** is lit nearly as much as a head far from the camera.
  At 80 cm the wall has to be about 1.1 m or more from the camera, more when the
  shoulders fill much of the picture. Nearer, the person is refused and that
  costs a try. This is accepted: the rule is what refuses pictures.

Under 72 pixels the answer is "Come closer" and costs no try. A face of 72
pixels or more that fails the lamp test does cost one.

**Learning at two distances.** Set-up takes nine looks as the person sits (five
straight, two to each side), then asks "Lean back a little" and takes three at a
face at most three quarters as wide. Each must be live and the same person as
the first nine. If after 15 seconds there is none, or the face was already too
small to ask, set-up ends with the nine; in the first case Settings says that it
learned from close by only. "Improve recognition" takes nine where the person
sits and does not ask to lean. Face data from before stays good; nobody has to
set up again.

**Windows.** Microsoft gives no distance on its page about face sign-in. It asks
presence sensors that use a camera to work from 0.2 to 1.2 m.

## What is kept

One file per account in `/var/lib/nexus-faced` (0700, files 0600), owned by the
service's own account `_nexus-face`, so that it and root can read it and no user
can. It holds numbers from
the model, the camera's USB identity, the model's name, the count and the
switch. **No picture is ever written.** The numbers are not encrypted. Another
camera, another model or another account name under the same user number makes
them worthless. "Remove" deletes the file at once. Removing the account does not
yet delete it.

The live picture goes only down the set-up window's own connection. While the
camera is on, the service writes the user's number to
`/run/nexus-faced/camera`, and the top bar shows the camera mark.

## Where the user meets it

Settings, Accounts, Sign-in options: "Face unlock" with "Set up", later "Improve
recognition", "Remove" and the administrator switch. Lock screen: it looks when
the cover is left and when the computer wakes, not when you press Win+L and sit
still. After a look that saw too little, the lock screen says "Too dark" or
"Come closer" (the service's `last` verb). At the first sign-in of an account,
once, a notice offers "Set up face unlock"; its button opens Sign-in options.
Login screen: only after a password sign-in since start-up, so never
right after switching on. "Not recognised" stays until a click on the sign.

## Decisions waiting for the owner

Taken while building; each stands until the owner says otherwise.

1. "Remove" deletes the face data at once, without a password or a question.
2. After start-up only the password allows face unlock, not a PIN. For this
   `nexus-authd` (root) tells the face service when the password was last used.
3. The password window shows a button and never looks by itself. Switching
   administrator use off asks no password.
4. The lock screen looks when the cover is left or the computer wakes, not
   right after Win+L.
5. A camera need not be on USB; it must be hardware and give grey pictures only.
6. A face too far away costs none of the three tries.
7. At the first sign-in the offer is one notice, not a page of a wizard.

## Weak points to review

- A program running as the user can ask `verify` for that user: it learns yes or
  no, turns the camera on (the mark shows) and can use up the three tries.
- **A flat print may pass the light test.** The "depth" rule compares the added
  light of the middle and the edge, which is also what the ink does: a print
  whose middle is lighter than its edge, held away from the wall, passes it at
  any distance (tried with made-up pictures). Then only the recogniser is in the
  way, and it is made to know a face in a print. This was so before the change
  of distance too.
- A small photo, such as on an identity card, can now be large enough when held
  14 cm from the camera. The most a small face may add refuses a bright one; a
  grey print or a weak lamp may stay under it.
- A new face now has twelve looks and not nine, three of them small ones that
  say less about the person. Each look is one more chance for a stranger. Forty
  is still the most, which is what the threshold was chosen for. How alike a
  stranger's far look is to a stored one is not known.
- With the administrator switch on, a program that takes the place of our
  password window could send the face mark while the person sits there, and gain
  root without a click. The fingerprint reader needs a touch; a camera does not.
  This is why the switch starts off.
- The same program could use an allowed face to authorise a new set-up.
- With a build that has the models, the thresholds above are in use unmeasured.
  Face unlock may refuse its owner, or accept somebody else or a picture.
- A made-up USB camera that claims the same identity and replays a recorded pair
  of pictures would pass.
- Another account on the computer can keep the eight connections busy. That
  only leaves the password.

## Not done

- The login screen does not say "Too dark" or "Come closer".
- The first sign-in offer is a notice, not a page of a set-up wizard: an
  installed account has none.
- Only `GREY` cameras; `Y10` and `Y16` count as infrared but are not read.
  Cameras that need the media controller or libcamera (most MIPI ones, such as
  Intel's IPU) give no grey pictures and are not supported.
- No command is sent to any camera (see below).

## The models

Two files from OpenCV Zoo, used unchanged. They are not in git.

| File | Job | Bytes | Licence | SHA-256 |
|---|---|---|---|---|
| `face_detection_yunet_2023mar.onnx` | finds faces | 232589 | MIT | `8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4` |
| `face_recognition_sface_2021dec.onnx` | tells people apart | 38696353 | Apache-2.0 | `0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79` |

Addresses:

- https://github.com/opencv/opencv_zoo/raw/refs/heads/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx
- https://github.com/opencv/opencv_zoo/raw/refs/heads/main/models/face_recognition_sface/face_recognition_sface_2021dec.onnx

The publisher does not say what either was trained on, and gives no accuracy for
infrared pictures. The licence texts are in `tools/models/`.

**Building with them:**

```sh
NEXUS_FACE_MODELS=/folder/with/both tools/iso/build-bins.sh OUT   # from a folder
NEXUS_FACE_MODELS=fetch tools/iso/build-bins.sh OUT               # downloads them
```

then `tools/deb/build.sh --bins OUT --out DIR`. A release must set this, or it
has no face unlock; `build-bins.sh` says which it did. The package puts the files
in `/usr/share/nexus/face`, and the ISO installs that package.
`tools/models/test.sh FOLDER` tries what the script refuses.

**Running them:** `tract-onnx` 0.23.12, plain Rust, on one processor core,
without its transformer operators. It is in `nexus-faced` only. Both files load
with no operator missing. The detector takes 1x3x640x640 and gives twelve
outputs (`cls`, `obj`, `bbox`, `kps` at strides 8, 16 and 32); the recogniser
takes 1x3x112x112 and gives 128 numbers. The numbers have not been compared
with another program's for the same input.

**Thresholds are unchecked.** A face counts from score 0.9, boxes overlapping by
more than 0.3 are one, and two faces are one person from a cosine of 0.5. The
first two are from memory of OpenCV's examples, made for colour pictures. OpenCV's
0.363 for the third is meant for two pictures; a look is held against up to forty,
so ours is stricter, and a person not known types the password. The
limits of the light test and the guess of the head's turn are guesses too.

## What it costs

Measured on 26 December 2026 on a desktop (Intel i5-14400), release build, with
a drawn face and a made-up camera at 30 pictures a second
(`cargo run --release -p face-standin --example measure -- FOLDER`). The laptop
has not been measured. It was measured before the second look: a face under 96
pixels, or an empty room, now costs one more search (21 ms) for each pair, and
one more when its numbers are taken. That has not been measured.

| | Measured |
|---|---|
| Checking both files (first question after a change) | about 40 ms |
| Loading both models | 130 to 180 ms |
| Finding a face in one picture | 21 ms |
| The numbers of a face, finding it again first | 49 ms |
| A look that says yes, from the request | about 490 ms |
| A look with nobody there | 5.3 s, the limit of an attempt |
| Memory at the peak of a look (with the test's own) | 155 to 166 MB |
| Memory after a look (with the test's own) | 19 to 30 MB |
| The shipped service at rest | 4.0 to 4.3 MB; it ends after three idle minutes |
| `nexus-faced` program | 24.9 MB (was 2.4), and 37 MB of models |

`PLAN.md` asks for about one second per attempt, and under 600 MB for the whole
idle system. The unit allows 600 MB (`MemoryMax`).

## The infrared light

Many infrared cameras light their lamp by themselves and alternate it. Some need
to be told first, over USB video's "extension unit" controls; without that their
pictures stay dark, and face unlock says "Too dark". A lamp that is always on is
refused too, because nothing can be compared.

**Lenovo Yoga Slim 7i, Core Ultra 5 155H:** no source about this machine's
infrared camera or lamp was found (searched 26 December 2026). It is unknown
whether it needs a command, and whether its camera is on USB or behind Intel's
IPU. To find out without changing anything: `v4l2-ctl --list-devices` and
`v4l2-ctl -d /dev/videoN --list-formats-ext` (an infrared camera offers `GREY`).

The nearest report is about another model, the **Yoga Pro 7 14IMH9 (83E2), Core
Ultra 7 155H**: USB camera 30c9:00c2, `GREY` 640x360, lamp switched through UVC
unit 7, selector 6 (the Microsoft camera extension), alternating mode, according
to https://github.com/cicciovillari/iris-unlock. One person's project, not
confirmed by us, and no reason to assume the Slim 7i has the same camera.

Reported as needing help, by users of linux-enable-ir-emitter, also not
confirmed: ThinkPad X13 Yoga Gen 4 (5986:118c) and IdeaPad Pro 5 16IPH11
(5986:2183), in
https://github.com/EmixamPP/linux-enable-ir-emitter/issues/301.

**Doing it safely.** NexusOS sends nothing today. The tool above tries controls
one after another until the lamp lights, and warns: "The camera firmware may get
corrupted during the process." In the issue above a write to a vendor's own
control is reported to hang a camera until power off. We will not search. If we
add it:

1. Only Microsoft's documented control: unit
   `{0F3F95DC-2632-4C4E-92C9-A04782F43BC8}`, selector `0x06` (face
   authentication), mode bit D1 "alternating frame illumination".
2. Ask before writing (`UVCIOC_CTRL_QUERY`: `GET_INFO`, `GET_LEN`, `GET_MAX`) and
   write only when the camera itself offers D1 for that interface.
3. Keep the present value, set it only while pictures are taken, put it back.
4. A vendor's own control only from a list of exact USB identities that somebody
   has tried on that machine, with the exact bytes; never guessed.

Sources:

- https://learn.microsoft.com/en-us/windows-hardware/drivers/stream/uvc-extensions-1-5
- https://docs.kernel.org/userspace-api/media/drivers/uvcvideo.html
- https://github.com/EmixamPP/linux-enable-ir-emitter

The Arch wiki page on Howdy could not be read.

## Tests

`cargo test -p face-standin` (refusals first, over the real socket),
`cargo test -p nexus-faced` (file checks, decoding and the second look with a
made-up network; `tests/distance.rs` has made-up pictures of a head, prints and
a screen at 30 to 100 cm),
`tools/dev/smoke.sh face face-screens face-offer` (real PAM, polkit,
`nexus-authd`, lock and login screen, Settings; pictures light and dark). With
the two files at hand:

```sh
NEXUS_FACE_MODELS=/folder cargo test --release -p nexus-faced --test real_models -- --ignored
```

A rule stands in for the password window in the scenarios, because a container
has no login session; the real window asking for this has not been seen. The
stand-in is a program of its own that no packaging script lists, and
`build-bins.sh` fails if its marker is in a program.

## To test on the laptop

Keep your password at hand: it always works. Stop at the first step that fails
and keep what it printed.

1. Build the package with the models (above) and install it with
   `sudo apt install ./nexusos-VERSION.deb`, then restart.
2. `systemctl status nexus-faced.socket` shows it listening.
3. `sudo apt install v4l-utils`, then `v4l2-ctl --list-devices`, and for each
   `/dev/videoN`: `v4l2-ctl -d /dev/videoN --list-formats-ext`. Note whether one
   offers `GREY` and nothing else.
4. Settings, Accounts, Sign-in options. "Face unlock" must offer "Set up". "Not
   available" or no row means step 3 found no camera we can use.
5. Set up. Watch whether the infrared lamp blinks and the picture moves, and how
   long it takes. "Too dark" in good light means the lamp needs a command.
6. `journalctl -u nexus-faced -b` shows no error.
7. Lock with Win+L, then press a key. Note the time to unlock. Try ten times,
   also with glasses, in the dark and against a window.
8. **Photos:** hold up a printed photo of you, then a photo on a phone and a
   tablet, at several distances. None may unlock. Then other people, several,
   and a relative if one is willing.
9. Fail three times: only the password may work, until you have used it.
10. Restart: the login screen must not look for a face. Sign in with the PIN and
    lock: it must still ask for the password. After a password, sign out and
    look at the login screen.
11. Turn on "Face unlock for administrator actions". The password window must
    show a button, never look by itself, and `sudo` must not look at all.
12. "Remove", then check that `sudo ls /var/lib/nexus-faced` shows no file for
    your account.
13. `systemd-analyze security nexus-faced.service`, and `ps -o rss= -C nexus-faced`
    during and after a look.

### Distance

Set up again, leaning back when asked. Measure the distance from the camera with
a tape. This command prints ten lines of numbers for what the camera sees now,
against your stored face. It runs only as root, keeps and counts nothing, and
prints no picture and no name:

```sh
sudo python3 -I -c 'import socket, sys
s = socket.socket(socket.AF_UNIX); s.connect("/run/nexus-faced.sock")
s.sendall(b"measure\0" + sys.argv[1].encode() + b"\0\n")
print(s.makefile().read(), end="")' "$USER"
```

At **30, 50, 80 and 100 cm**, once in a lit room and once in the dark:

1. Run the command with yourself in front. Note `face` (pixels wide), `added`
   (and its least and most), `near`, `depth`, `likeness`, `live` and `brightest`.
2. Lock and try ten times. Note how many unlock, how long it takes, and what the
   lock screen says when not. Use the password between tries, so that three
   failures do not stop it.
3. With a printed photo of yourself (matte and glossy, on the wall and held in
   the air, cut out too), a phone and a tablet showing your photo: run the
   command, then try. **None may unlock.** Also hold a small photo, such as an
   identity card, 10 to 20 cm from the camera.
4. Another person, and a relative if one is willing: run the command (the
   `likeness` is the number that matters; it must stay well under 0.5), then try
   ten times. None may unlock.
5. You and another person together, one at the edge of the picture: must not
   unlock.

Also: at 80 cm move towards a wall until it stops working and note how far the
wall is; and set up once without leaning back.

To switch the whole feature off: `sudo systemctl mask --now nexus-faced.socket`.
