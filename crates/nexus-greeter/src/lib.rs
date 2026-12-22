//! `nexus-greeter` protocol framing (greetd IPC) & Windows Hello-style biometric auth engine.

/// Escapes a string safely for JSON serialization without external crates.
fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GreetdRequest {
    CreateSession { username: String },
    PostAuthMessageResponse { response: Option<String> },
    StartSession { cmd: Vec<String> },
    CancelSession,
}

impl GreetdRequest {
    pub fn to_json(&self) -> String {
        match self {
            Self::CreateSession { username } => {
                format!(r#"{{"type":"create_session","username":"{}"}}"#, json_escape(username))
            }
            Self::PostAuthMessageResponse { response: Some(r) } => {
                format!(r#"{{"type":"post_auth_message_response","response":"{}"}}"#, json_escape(r))
            }
            Self::PostAuthMessageResponse { response: None } => {
                r#"{"type":"post_auth_message_response","response":null}"#.into()
            }
            Self::StartSession { cmd } => {
                let items: Vec<String> = cmd.iter().map(|s| format!(r#""{}""#, json_escape(s))).collect();
                format!(r#"{{"type":"start_session","cmd":[{}]}}"#, items.join(","))
            }
            Self::CancelSession => r#"{"type":"cancel_session"}"#.into(),
        }
    }

    /// Encodes as `greetd` IPC wire frame: 4-byte LE length prefix + UTF-8 JSON.
    pub fn encode_frame(&self) -> Vec<u8> {
        let json = self.to_json();
        let bytes = json.as_bytes();
        let mut frame = Vec::with_capacity(4 + bytes.len());
        frame.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        frame.extend_from_slice(bytes);
        frame
    }
}

/// Decodes a `greetd` IPC wire frame, rejecting truncated or oversized frames.
pub fn decode_frame(buf: &[u8]) -> Result<String, &'static str> {
    if buf.len() < 4 {
        return Err("truncated length prefix");
    }
    let len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len == 0 || len > 1_048_576 {
        return Err("invalid frame length");
    }
    if buf.len() < 4 + len {
        return Err("truncated payload");
    }
    std::str::from_utf8(&buf[4..4 + len])
        .map(|s| s.to_string())
        .map_err(|_| "invalid utf-8 payload")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GreeterMode {
    Login,
    LockScreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BioMethod {
    Fingerprint,
    IrFace,
    Password,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthStatus {
    Ready,
    Scanning { method: BioMethod },
    Authenticated { method: BioMethod },
    Failed { message: String, attempts_left: u8 },
    LockedOut { seconds_remaining: u32 },
}

pub struct GreeterState {
    pub mode: GreeterMode,
    pub users: Vec<String>,
    pub selected_user: usize,
    pub sessions: Vec<String>,
    pub selected_session: usize,
    pub fingerprint_available: bool,
    pub ir_face_available: bool,
    pub max_attempts: u8,
    pub failed_attempts: u8,
    pub lockout_seconds: u32,
    pub status: AuthStatus,
}

impl GreeterState {
    pub fn new(mode: GreeterMode, users: Vec<String>) -> Self {
        let users = if users.is_empty() { vec!["user".into()] } else { users };
        Self {
            mode,
            users,
            selected_user: 0,
            sessions: vec!["nexus-session".into(), "tty-fallback".into()],
            selected_session: 0,
            fingerprint_available: true,
            ir_face_available: true,
            max_attempts: 5,
            failed_attempts: 0,
            lockout_seconds: 0,
            status: AuthStatus::Ready,
        }
    }

    pub fn current_user(&self) -> &str {
        &self.users[self.selected_user % self.users.len()]
    }

    pub fn current_session(&self) -> &str {
        &self.sessions[self.selected_session % self.sessions.len()]
    }

    pub fn start_biometric_scan(&mut self, method: BioMethod) -> bool {
        if self.lockout_seconds > 0 {
            return false;
        }
        match method {
            BioMethod::Fingerprint if self.fingerprint_available => {
                self.status = AuthStatus::Scanning { method };
                true
            }
            BioMethod::IrFace if self.ir_face_available => {
                self.status = AuthStatus::Scanning { method };
                true
            }
            _ => false,
        }
    }

    pub fn on_auth_result(&mut self, method: BioMethod, success: bool) {
        if self.lockout_seconds > 0 {
            return;
        }
        if success {
            self.failed_attempts = 0;
            self.status = AuthStatus::Authenticated { method };
        } else {
            self.failed_attempts = self.failed_attempts.saturating_add(1);
            if self.failed_attempts >= self.max_attempts {
                self.lockout_seconds = 30;
                self.status = AuthStatus::LockedOut { seconds_remaining: 30 };
            } else {
                let left = self.max_attempts - self.failed_attempts;
                let msg = match method {
                    BioMethod::Fingerprint => "Fingerprint not recognized. Try again or use password.".into(),
                    BioMethod::IrFace => "Face not matched. Use fingerprint or password.".into(),
                    BioMethod::Password => "Incorrect password.".into(),
                };
                self.status = AuthStatus::Failed { message: msg, attempts_left: left };
            }
        }
    }

    pub fn tick_lockout(&mut self, seconds: u32) {
        if self.lockout_seconds == 0 {
            return;
        }
        self.lockout_seconds = self.lockout_seconds.saturating_sub(seconds);
        if self.lockout_seconds == 0 {
            self.failed_attempts = 0;
            self.status = AuthStatus::Ready;
        } else {
            self.status = AuthStatus::LockedOut { seconds_remaining: self.lockout_seconds };
        }
    }

    pub fn next_user(&mut self) {
        self.selected_user = (self.selected_user + 1) % self.users.len();
        if self.lockout_seconds == 0 {
            self.status = AuthStatus::Ready;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greetd_frame_roundtrip_and_escaping() {
        let req = GreetdRequest::PostAuthMessageResponse {
            response: Some("p@ss\"word\\1\n".into()),
        };
        let frame = req.encode_frame();
        let decoded = decode_frame(&frame).unwrap();
        assert_eq!(decoded, r#"{"type":"post_auth_message_response","response":"p@ss\"word\\1\n"}"#);
    }

    #[test]
    fn decode_rejects_malformed_frames() {
        assert_eq!(decode_frame(&[1, 0]), Err("truncated length prefix"));
        assert_eq!(decode_frame(&[0, 0, 0, 0]), Err("invalid frame length"));
        assert_eq!(decode_frame(&[5, 0, 0, 0, b'a', b'b']), Err("truncated payload"));
        assert_eq!(decode_frame(&[2, 0, 0, 0, 0xff, 0xfe]), Err("invalid utf-8 payload"));
    }

    #[test]
    fn biometric_scan_and_lockout_flow() {
        let mut g = GreeterState::new(GreeterMode::LockScreen, vec!["alice".into(), "bob".into()]);
        assert!(g.start_biometric_scan(BioMethod::IrFace));
        assert_eq!(g.status, AuthStatus::Scanning { method: BioMethod::IrFace });

        g.on_auth_result(BioMethod::IrFace, false);
        assert!(matches!(g.status, AuthStatus::Failed { attempts_left: 4, .. }));

        for _ in 0..4 {
            g.on_auth_result(BioMethod::Password, false);
        }
        assert_eq!(g.status, AuthStatus::LockedOut { seconds_remaining: 30 });
        assert!(!g.start_biometric_scan(BioMethod::Fingerprint));

        g.tick_lockout(10);
        assert_eq!(g.status, AuthStatus::LockedOut { seconds_remaining: 20 });
        g.tick_lockout(25);
        assert_eq!(g.status, AuthStatus::Ready);
        assert_eq!(g.failed_attempts, 0);
    }

    #[test]
    fn unavailable_biometric_refuses_scan() {
        let mut g = GreeterState::new(GreeterMode::Login, vec![]);
        g.ir_face_available = false;
        assert!(!g.start_biometric_scan(BioMethod::IrFace));
        assert!(!g.start_biometric_scan(BioMethod::Password));
        assert!(g.start_biometric_scan(BioMethod::Fingerprint));
        g.on_auth_result(BioMethod::Fingerprint, true);
        assert_eq!(g.status, AuthStatus::Authenticated { method: BioMethod::Fingerprint });
        assert_eq!(g.current_user(), "user");
        assert_eq!(g.current_session(), "nexus-session");
    }

    #[test]
    fn oversized_frame_and_lockout_user_switch() {
        let huge_len = (1_048_577u32).to_le_bytes();
        assert_eq!(decode_frame(&huge_len), Err("invalid frame length"));
        let esc = GreetdRequest::CreateSession { username: "a\x00b\tc".into() }.to_json();
        assert!(esc.contains(r"\u0000"));
        assert!(esc.contains(r"\t"));

        let mut g = GreeterState::new(GreeterMode::LockScreen, vec!["alice".into(), "bob".into()]);
        for _ in 0..5 { g.on_auth_result(BioMethod::Password, false); }
        g.next_user();
        assert_eq!(g.current_user(), "bob");
        assert!(matches!(g.status, AuthStatus::LockedOut { .. }));
        // Auth result during lockout is ignored
        g.on_auth_result(BioMethod::Password, true);
        assert!(matches!(g.status, AuthStatus::LockedOut { .. }));
    }
}
