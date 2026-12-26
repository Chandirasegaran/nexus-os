# Face unlock

Built for 0.1.2 and **hidden**: no recognition model is in the system, so no row,
sign or button shows, and `nexus-faced.socket` does not even start (it needs the
folder `/usr/share/nexus/face`, which nothing creates yet). Everything below was
tried with a made-up camera and model only. **No real infrared camera has been
tried.** It is not certified and gets its own security review (phase 6 of
`PLAN.md`).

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

## Limits

- **Infrared only.** A camera counts when it is hardware (on USB, PCI, I2C or
  the platform bus) and offers grey pictures and nothing else; only the `GREY`
  form is read. A camera made by software, such as v4l2loopback, never counts. Ordinary webcams are refused:
  Settings says "Needs an infrared camera: a photo could fool an ordinary one."
  With no camera at all, nothing is shown.
- **Lamp on and off.** Pictures are taken in pairs. The face must get at least 30
  (of 255) more light with the lamp on, 1.8 times what the background gets, and
  its middle 1.12 times what its edge gets. A screen adds nothing; flat paper is
  lit like its surroundings or evenly. A camera whose lamp never goes off is
  refused. **These numbers are guesses** and must be measured on real cameras.
  A shaped mask would pass, and a curved print might.
- **Exactly one face**, accepted in two pairs one after the other.
- **Three failures**, then the password only, until the password is used again.
  The count is written before the camera opens. "Nobody there", "too dark", a
  face too far away and a camera fault do not count.
- **The password first after start-up.** `nexus-authd` tells the service (verb
  `since`, for `_nexus-face` alone) when the password was last used. A PIN does
  not count, nor the setting that allows a PIN at start. A locked password means
  no face either.
- **Administrator actions:** off until switched on (with the password). Even
  then the password window only shows a button, "Use face unlock": it never
  looks by itself. Never for `sudo`, SSH or the text console.
- **Set-up takes the password**, in the password window, which offers neither
  PIN nor finger for it. The permission belongs to that one connection.
- **A missing or broken service** is a no. On the lock screen face unlock is a
  conversation of its own beside the password; at login and in the password
  window it is a line that is ignored unless it succeeds.

## What is kept

One file per account in `/var/lib/nexus-faced` (0700, files 0600): numbers from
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
- With the administrator switch on, a program that takes the place of our
  password window could send the face mark while the person sits there, and gain
  root without a click. The fingerprint reader needs a touch; a camera does not.
  This is why the switch starts off.
- The same program could use an allowed face to authorise a new set-up.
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

The loader is `crates/nexus-faced/src/model.rs`: it looks for the two files in
`/usr/share/nexus/face`, prepares the pictures and reads the answers as OpenCV's
`face_detect.cpp` and `face_recognize.cpp` do. It is tested with a made-up
network only. **A download alone does not switch anything on:** a library that
runs ONNX files must still be added behind its `Runtime` trait (`tract-onnx`,
pure Rust, is the candidate; nobody has checked that it runs these files). The
score, overlap and likeness thresholds and the guess of the head's turn must be
measured with the real models on a real infrared camera.

Figures are the publishers' own. None says anything about infrared pictures.

| Model | Job | Size | Licence of the weights | May we ship it | Accuracy | CPU time |
|---|---|---|---|---|---|---|
| YuNet `face_detection_yunet_2023mar.onnx` | finds faces | 227 KB | MIT | yes; training data not stated | WIDER Face 0.83 / 0.82 / 0.71 (its table says 0.88 / 0.87 / 0.75) | 0.7 ms at 160x120, i7-12700K |
| SFace `face_recognition_sface_2021dec.onnx` | tells people apart | 36.9 MB | Apache-2.0 | yes; training data not stated | 0.9940 (data set not named) | 5.1 ms, i7-12700K; 69 ms, Raspberry Pi 4 |
| dlib ResNet v1 + 5-point landmarks | tells people apart | 20.4 + 5.4 MB | public domain (CC0) | yes; trained partly on pictures taken from the internet | LFW 99.38 % | not found |
| AuraFace v1 `glintr100.onnx` | tells people apart | 261 MB | Apache-2.0 | yes, but too large | LFW 99.65 % | not found |
| InsightFace `buffalo` packs | both | 16 to 407 MB | non-commercial research only | **no** | LFW up to 99.83 % | not found |
| EdgeFace (Idiap) | tells people apart | not checked | not checked | not checked | not checked | not checked |

Sources:

- https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet
- https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface
- https://github.com/opencv/opencv_zoo/tree/main/benchmark
- https://github.com/davisking/dlib-models
- https://huggingface.co/fal/AuraFace-v1
- https://github.com/deepinsight/insightface/tree/master/model_zoo

**Recommended: YuNet and SFace.** Small, fast, ONNX, and licences that allow
redistribution. One permission covers both files, from:

- https://github.com/opencv/opencv_zoo/raw/refs/heads/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx
- https://github.com/opencv/opencv_zoo/raw/refs/heads/main/models/face_recognition_sface/face_recognition_sface_2021dec.onnx

Neither was downloaded. Write down their SHA-256 when they are. SFace has no
published infrared accuracy and its training data is not named: before release it
must be measured with infrared pictures of several people, and the threshold set
from that.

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
`tools/dev/smoke.sh face face-screens` (real PAM, polkit, `nexus-authd`, lock and
login screen, Settings; pictures light and dark). A rule stands in for the
password window there, because a container has no login session; the real window
asking for this has not been seen. The stand-in is a program of its own that no
packaging script lists, and `build-bins.sh` fails if its marker is in a program.

On a real computer, before release: which cameras are found; the lamp; the
thresholds with photos, screens, prints and several people; speed; the unit's
fence (`systemd-analyze security nexus-faced`); the password window for set-up;
login through greetd by face.
