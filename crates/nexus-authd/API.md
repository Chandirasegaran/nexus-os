# PIN and fingerprint: what Settings and the installer use

## PIN

`nexus_auth::pin` (crate `nexus-auth`, `default-features = false` is enough).
The socket is `pin::SOCKET`. Call it from a worker thread: a check of the
password takes seconds after a mistake.

```rust
use nexus_auth::pin::{self, Reply};
let socket = std::path::Path::new(pin::SOCKET);
pin::offer(user);                                           // Some(Ready(n) | Ok | PasswordFirst | Off | None)
pin::ask(socket, &[b"status", user])?;                       // None | Set{at_start} | Off{at_start}
pin::ask(socket, &[b"set", user, password, new_pin])?;       // Ok | No | Wait(s) | BadPin
pin::ask(socket, &[b"remove", user, password])?;             // Ok | No | Wait(s)
pin::ask(socket, &[b"at-start", user, password, b"1"])?;     // or b"0"
pin::ask(socket, &[b"auto", user])?;                         // Ok (on) | No (off)
pin::ask(socket, &[b"auto", user, password, b"0"])?;         // or b"1"
pin::ask(socket, &[b"same", user, word])?;                   // Ok: that is the PIN | No
pin::keyring(socket, user, pin);                             // root only: Some(password) or None
```

- `user` is the login name. A program run by a user reaches only its own
  account; any other name gives `Denied`.
- Hold `password` and `new_pin` in `nexus_auth::secret::Secret`.
- A PIN is 4 to 32 characters. `Off` means five wrong tries; the next sign-in
  with the password switches it on again.
- `at_start`: the PIN also works for the first sign-in after start-up (the
  keyring then asks once). Off unless set.
- `auto`: the PIN opens without Enter. On unless switched off; off, `offer`
  says `Ok` instead of `Ready(length)`.
- `offer` is what a sign-in screen asks: `Ok` or `Ready(length)` means show the PIN. The login
  screen (`_greetd`) may ask this about any account, and nothing else.
- To check a PIN through PAM, send it as `Secret::as_pin` (marked); unmarked
  text is a password and never reaches the PIN.
- `same` is for a password about to be set elsewhere (remote desktop), which
  must not be the PIN. It answers only for words of 10 characters or more,
  counts no try and needs no password.
- `keyring NAME [PIN]` is for the login screen's PAM module. Every peer but root
  gets `denied`, the account itself too. The answer is `password LENGTH`, a line
  end and the bytes, or `no`. It is not a `Reply`, so nothing can print it. A PIN
  given must be the account's; a face gives none.
- A missing socket (live system, no package) means: hide the PIN page.

## Fingerprint

Enrolment goes straight to `fprintd` on the system bus
(`net.reactivated.Fprint`), which asks for the password through polkit:

1. `Manager.GetDefaultDevice` → device object. An error means no reader: hide
   the page.
2. `Device.ListEnrolledFingers(user)` (error `NoEnrolledPrints` = none).
3. `Device.Claim(user)`, `Device.EnrollStart("right-index-finger")`, follow the
   `EnrollStatus` signal until `done` is true, `Device.EnrollStop`,
   `Device.Release`.
4. `Device.DeleteEnrolledFinger(finger)` while claimed to remove one.

Nothing else to switch on: the lock screen starts the reader whenever a finger
is enrolled. Show under the page that the password always keeps working.

## Idle times

`settings.toml`, section `[power]`, read by `nexus-comp` (seconds; 0 = never):
`dim_after_s` (300), `lock_after_s` (300, **counted from the dimming**, or from
the last input when `dim_after_s` is 0) and `screen_off_after_s` (600).
