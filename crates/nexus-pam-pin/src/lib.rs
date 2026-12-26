//! `pam_nexus_pin.so`: asks `nexus-authd`, and decides nothing itself.
//!
//! In a `auth` line:
//! - no argument: what is marked as a PIN (`pin::MARK`) is checked, anything
//!   else is left to the password check, so a password never costs a PIN try;
//! - `reset`: after the password was accepted, tell the service so;
//! - `finger`: succeed only for an empty answer, and only if the password was
//!   used since the computer started: the caller wants the fingerprint reader;
//! - `boot`: succeed only if the password was used since the computer started,
//!   for the fingerprint reader.
//!
//! `socket=/path` is for the tests.

use nexus_auth::pin::{self, PIN_LENGTH, Reply};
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
    let Some(typed) = typed.strip_prefix(&[pin::MARK]) else {
        return AUTH_ERR;
    };
    // Longer or shorter than any PIN: no try is used up.
    let length = std::str::from_utf8(typed).map_or(0, |t| t.chars().count());
    if !PIN_LENGTH.contains(&length) {
        return AUTH_ERR;
    }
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
