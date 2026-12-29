//! `pam_nexus_pin.so`: asks `nexus-authd`, and decides nothing itself.
//!
//! In a `auth` line:
//! - no argument: what is marked as a PIN (`pin::MARK`) is checked, anything
//!   else is left to the password check, so a password never costs a PIN try;
//! - `reset`: after the password was accepted, tell the service so;
//! - `finger`: succeed only for an empty answer, and only if the password was
//!   used since the computer started: the caller wants the fingerprint reader;
//! - `boot`: succeed only if the password was used since the computer started,
//!   for the fingerprint reader;
//! - `keyring`: after a face or a PIN was accepted, put the password that
//!   `nexus-authd` holds in the PIN's place, so that the keyring opens. It
//!   decides nothing about the sign-in. On any failure what was typed stays as
//!   it is, and the line must then skip `pam_gnome_keyring`.
//!
//! The `keyring` line names this module by a second file name,
//! `pam_nexus_keyring.so`: an older package does not have that file, so after a
//! downgrade the line is skipped. The older module under its own name would
//! have checked the PIN again and passed it on to the keyring.
//!
//! `socket=/path` is for the tests.

use nexus_auth::{
    face,
    pin::{self, PIN_LENGTH, Reply},
    secret::{LIMIT, wipe},
};
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    path::PathBuf,
};

const SUCCESS: c_int = 0;
const AUTH_ERR: c_int = 7;
const AUTHINFO_UNAVAIL: c_int = 9;
const AUTHTOK: c_int = 6;

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_get_user(handle: *mut c_void, user: *mut *const c_char, prompt: *const c_char) -> c_int;
    fn pam_get_authtok(
        handle: *mut c_void,
        item: c_int,
        token: *mut *const c_char,
        prompt: *const c_char,
    ) -> c_int;
    fn pam_get_item(handle: *const c_void, item: c_int, value: *mut *const c_void) -> c_int;
    fn pam_set_item(handle: *mut c_void, item: c_int, value: *const c_void) -> c_int;
}

/// A marked PIN of a length a PIN can have, without its mark.
fn marked_pin(typed: &[u8]) -> Option<&[u8]> {
    let typed = typed.strip_prefix(&[pin::MARK])?;
    let length = std::str::from_utf8(typed).map_or(0, |t| t.chars().count());
    PIN_LENGTH.contains(&length).then_some(typed)
}

fn open_keyring(handle: *mut c_void, socket: &std::path::Path, user: &[u8]) -> c_int {
    let mut token: *const c_void = std::ptr::null();
    // SAFETY: the item is what PAM holds as the password, or null.
    let typed = unsafe {
        if pam_get_item(handle, AUTHTOK, &mut token) != SUCCESS || token.is_null() {
            return AUTH_ERR;
        }
        CStr::from_ptr(token.cast()).to_bytes()
    };
    // What a face sends, or nothing: asked without a PIN.
    let pin = if typed.is_empty() || typed == [face::MARK] {
        None
    } else {
        match marked_pin(typed) {
            Some(pin) => Some(pin),
            None => return AUTH_ERR,
        }
    };
    let Some(password) = pin::keyring(socket, user, pin) else {
        return AUTH_ERR;
    };
    let mut text = [0u8; LIMIT + 1];
    let length = password.as_bytes().len();
    text[..length].copy_from_slice(password.as_bytes());
    // A NUL would cut it short, and the keyring would get another password.
    let set = !password.as_bytes().contains(&0)
        // SAFETY: a NUL-ended string, which PAM copies.
        && unsafe { pam_set_item(handle, AUTHTOK, text.as_ptr().cast()) } == SUCCESS;
    wipe(&mut text);
    if set { SUCCESS } else { AUTH_ERR }
}

fn run(handle: *mut c_void, args: &[String]) -> c_int {
    let socket = args
        .iter()
        .find_map(|a| a.strip_prefix("socket="))
        .map_or_else(|| PathBuf::from(pin::SOCKET), PathBuf::from);
    let mut user = std::ptr::null();
    // SAFETY: PAM's own handle; `user` is set on success and lives with it.
    let user = unsafe {
        if pam_get_user(handle, &mut user, std::ptr::null()) != SUCCESS || user.is_null() {
            return AUTHINFO_UNAVAIL;
        }
        CStr::from_ptr(user).to_bytes()
    };
    let answer = |words: &[&[u8]]| match pin::ask(&socket, words) {
        Ok(Reply::Ok) => SUCCESS,
        Ok(_) => AUTH_ERR,
        Err(_) => AUTHINFO_UNAVAIL,
    };
    if args.iter().any(|a| a == "keyring") {
        return open_keyring(handle, &socket, user);
    }
    if args.iter().any(|a| a == "boot") {
        return answer(&[b"boot", user]);
    }
    if args.iter().any(|a| a == "reset") {
        let mut token: *const c_void = std::ptr::null();
        // SAFETY: the item is the password PAM holds, or null.
        unsafe {
            if pam_get_item(handle, AUTHTOK, &mut token) != SUCCESS || token.is_null() {
                return AUTHINFO_UNAVAIL;
            }
            return answer(&[b"used", user, CStr::from_ptr(token.cast()).to_bytes()]);
        }
    }
    let mut token = std::ptr::null();
    // SAFETY: PAM asks for the password once and keeps it for the next module.
    let typed = unsafe {
        if pam_get_authtok(handle, AUTHTOK, &mut token, std::ptr::null()) != SUCCESS
            || token.is_null()
        {
            return AUTH_ERR;
        }
        CStr::from_ptr(token).to_bytes()
    };
    if args.iter().any(|a| a == "finger") {
        return if typed.is_empty() {
            answer(&[b"boot", user])
        } else {
            AUTH_ERR
        };
    }
    // Longer or shorter than any PIN: no try is used up.
    let Some(typed) = marked_pin(typed) else {
        return AUTH_ERR;
    };
    answer(&[b"check", user, typed])
}

/// # Safety
/// Called by PAM with its handle and `count` C strings.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pam_sm_authenticate(
    handle: *mut c_void,
    _flags: c_int,
    count: c_int,
    values: *const *const c_char,
) -> c_int {
    let args: Vec<String> = (0..usize::try_from(count).unwrap_or(0))
        // SAFETY: PAM's argument list has `count` entries.
        .map(|i| unsafe { CStr::from_ptr(*values.add(i)).to_string_lossy().into_owned() })
        .collect();
    // A panic must not cross into the program that loaded us.
    std::panic::catch_unwind(|| run(handle, &args)).unwrap_or(AUTHINFO_UNAVAIL)
}

#[unsafe(no_mangle)]
pub extern "C" fn pam_sm_setcred(
    _handle: *mut c_void,
    _flags: c_int,
    _count: c_int,
    _values: *const *const c_char,
) -> c_int {
    SUCCESS
}
