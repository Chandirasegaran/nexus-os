//! `pam_nexus_face.so`: asks `nexus-faced`, and decides nothing itself. Only
//! the exact answer "yes" succeeds; no service, no answer, a late answer or
//! rubbish all fail, and the password keeps working beside it.
//!
//! In an `auth` line:
//! - no argument: the conversation is for the face alone (`nexus-lock-face`);
//! - `mark`: look only when what was typed is the face mark, which no person
//!   can type; anything else is left to the lines below;
//! - `admin`: an administrator action, refused unless the user allowed it.
//!
//! `socket=/path` is for the tests.

use nexus_auth::face::{self, Verdict};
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
}

fn run(handle: *mut c_void, args: &[String]) -> c_int {
    let socket = args
        .iter()
        .find_map(|a| a.strip_prefix("socket="))
        .map_or_else(|| PathBuf::from(face::SOCKET), PathBuf::from);
    if args.iter().any(|a| a == "mark") {
        let mut token = std::ptr::null();
        // SAFETY: PAM asks once and keeps the answer for the next module.
        let typed = unsafe {
            if pam_get_authtok(handle, AUTHTOK, &mut token, std::ptr::null()) != SUCCESS
                || token.is_null()
            {
                return AUTH_ERR;
            }
            CStr::from_ptr(token).to_bytes()
        };
        if typed != [face::MARK] {
            return AUTH_ERR;
        }
    }
    let mut user = std::ptr::null();
    // SAFETY: PAM's own handle; `user` is set on success and lives with it.
    let user = unsafe {
        if pam_get_user(handle, &mut user, std::ptr::null()) != SUCCESS || user.is_null() {
            return AUTHINFO_UNAVAIL;
        }
        CStr::from_ptr(user).to_str()
    };
    let Ok(user) = user else {
        return AUTH_ERR;
    };
    match face::verify(&socket, user, args.iter().any(|a| a == "admin")) {
        Ok(Verdict::Yes) => SUCCESS,
        Ok(_) => AUTH_ERR,
        Err(_) => AUTHINFO_UNAVAIL,
    }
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
