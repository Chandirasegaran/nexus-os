//! greetd's protocol: a 4-byte length in the machine's byte order and JSON.
//! greetd does the PAM work; we only carry prompts and answers.

use nexus_auth::secret::{LIMIT, Secret};
use serde::Deserialize;
use std::io::{self, Read, Write};

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Reply {
    Success,
    Error {
        error_type: String,
        #[serde(default)]
        description: String,
    },
    AuthMessage {
        auth_message_type: String,
        #[serde(default)]
        auth_message: String,
    },
}

/// Where a sign-in stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// PAM wants something else typed, such as a new password.
    Ask { text: String, visible: bool },
    /// The session starts when the greeter exits.
    Started,
    /// Refused. `note` is what PAM said, if anything.
    Refused { note: Option<String> },
    /// greetd itself is in trouble.
    Broken,
}

pub fn read(stream: &mut impl Read) -> io::Result<Reply> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_ne_bytes(length) as usize;
    if length > 65_536 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body)?;
    serde_json::from_slice(&body).map_err(io::Error::from)
}

pub fn send(stream: &mut impl Write, json: &[u8]) -> io::Result<()> {
    stream.write_all(&(json.len() as u32).to_ne_bytes())?;
    stream.write_all(json)
}

fn quote(text: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    for c in text.chars() {
        match c {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            c if (c as u32) < 0x20 => {
                out.extend_from_slice(format!("\\u{:04x}", c as u32).as_bytes());
            }
            c => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    out.push(b'"');
}

/// Send an answer to a prompt, leaving no copy of it behind.
fn answer(stream: &mut impl Write, secret: Option<&Secret>) -> io::Result<()> {
    // Reserved once, so that it never moves while it holds the password.
    let mut json = Vec::with_capacity(6 * LIMIT + 64);
    json.extend_from_slice(br#"{"type":"post_auth_message_response","response":"#);
    match secret {
        Some(s) => quote(s.as_str(), &mut json),
        None => json.extend_from_slice(b"null"),
    }
    json.push(b'}');
    let result = send(stream, &json);
    for b in &mut json {
        // SAFETY: a valid byte of the vector.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    result
}

fn request(stream: &mut impl Write, kind: &str, field: &str, value: &[&str]) -> io::Result<()> {
    let mut json = format!(r#"{{"type":"{kind}""#).into_bytes();
    if !field.is_empty() {
        json.extend_from_slice(format!(r#","{field}":"#).as_bytes());
        if field == "cmd" {
            json.push(b'[');
            for (i, v) in value.iter().enumerate() {
                if i > 0 {
                    json.push(b',');
                }
                quote(v, &mut json);
            }
            json.push(b']');
        } else {
            quote(value.first().copied().unwrap_or_default(), &mut json);
        }
    }
    json.push(b'}');
    send(stream, &json)
}

/// Follow greetd's prompts until it needs the person again. `secret` answers
/// the first hidden prompt; `waiting` says greetd is already at a prompt.
pub fn converse<S: Read + Write>(
    stream: &mut S,
    user: &str,
    mut secret: Option<Secret>,
    waiting: bool,
    session: &str,
) -> Step {
    let step = run(stream, user, &mut secret, waiting, session);
    let step = step.unwrap_or(Step::Broken);
    if matches!(step, Step::Refused { .. } | Step::Broken) {
        // A new try starts from nothing.
        if request(stream, "cancel_session", "", &[]).is_ok() {
            let _ = read(stream);
        }
    }
    step
}

fn run<S: Read + Write>(
    stream: &mut S,
    user: &str,
    secret: &mut Option<Secret>,
    waiting: bool,
    session: &str,
) -> io::Result<Step> {
    if waiting {
        answer(stream, secret.take().as_ref())?;
    } else {
        request(stream, "create_session", "username", &[user])?;
    }
    let mut note = None;
    let mut started = false;
    for _ in 0..16 {
        match read(stream)? {
            Reply::Success if started => return Ok(Step::Started),
            Reply::Success => {
                started = true;
                request(stream, "start_session", "cmd", &[session])?;
            }
            Reply::Error { .. } if started => return Ok(Step::Broken),
            Reply::Error { .. } => return Ok(Step::Refused { note }),
            Reply::AuthMessage {
                auth_message_type,
                auth_message,
            } => match auth_message_type.as_str() {
                "secret" => match secret.take() {
                    Some(s) => answer(stream, Some(&s))?,
                    None => {
                        return Ok(Step::Ask {
                            text: note.map_or(auth_message.clone(), |n| format!("{n}. {auth_message}")),
                            visible: false,
                        });
                    }
                },
                "visible" => {
                    return Ok(Step::Ask {
                        text: auth_message,
                        visible: true,
                    });
                }
                _ => {
                    note = Some(auth_message);
                    answer(stream, None)?;
                }
            },
        }
    }
    Ok(Step::Broken)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// greetd with a script of replies.
    struct Fake {
        replies: io::Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }

    impl Fake {
        fn new(replies: &[&str]) -> Self {
            let mut all = Vec::new();
            for r in replies {
                send(&mut all, r.as_bytes()).unwrap();
            }
            Self {
                replies: io::Cursor::new(all),
                sent: Vec::new(),
            }
        }
        fn sent(&self) -> String {
            String::from_utf8_lossy(&self.sent).into_owned()
        }
    }

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.replies.read(buf)
        }
    }
    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.sent.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    const ASK: &str = r#"{"type":"auth_message","auth_message_type":"secret","auth_message":"Password:"}"#;
    const OK: &str = r#"{"type":"success"}"#;
    const NO: &str = r#"{"type":"error","error_type":"auth_error","description":"x"}"#;

    fn secret(text: &str) -> Option<Secret> {
        let mut s = Secret::default();
        s.push(text);
        Some(s)
    }

    #[test]
    fn a_right_password_starts_the_session() {
        let mut f = Fake::new(&[ASK, OK, OK]);
        assert_eq!(converse(&mut f, "asha", secret("p\"w\\"), false, "/s"), Step::Started);
        assert!(f.sent().contains(r#""response":"p\"w\\""#), "{}", f.sent());
        assert!(f.sent().contains(r#""type":"start_session","cmd":["/s"]"#));
    }

    #[test]
    fn a_refusal_cancels_and_starts_nothing() {
        let mut f = Fake::new(&[ASK, NO, OK]);
        assert_eq!(converse(&mut f, "asha", secret("x"), false, "/s"), Step::Refused { note: None });
        assert!(f.sent().contains("cancel_session") && !f.sent().contains("start_session"));
    }

    #[test]
    fn a_second_prompt_waits_for_the_person() {
        let mut f = Fake::new(&[ASK, ASK]);
        let step = converse(&mut f, "asha", secret("x"), false, "/s");
        assert_eq!(step, Step::Ask { text: "Password:".into(), visible: false });
        assert!(!f.sent().contains("start_session"));
    }

    #[test]
    fn rubbish_and_silence_start_nothing() {
        for replies in [&[][..], &["not json"], &[r#"{"type":"odd"}"#], &[ASK]] {
            let mut f = Fake::new(replies);
            assert_eq!(converse(&mut f, "a", secret("x"), false, "/s"), Step::Broken);
            assert!(!f.sent().contains("start_session"));
        }
    }
}
