//! Session daemon supervisor with exponential backoff & crash circuit breaker,
//! and what the session needs before it starts: environment and autostart.

pub mod autostart;
pub mod env;

/// Programs we start hear every signal again: this process holds back the ones
/// it reads itself, and a child would keep that and never hear "please stop".
pub fn hears_signals(cmd: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: only async-signal-safe calls between fork and exec.
    #[allow(unsafe_code)]
    unsafe {
        cmd.pre_exec(|| {
            let mut none = std::mem::MaybeUninit::<libc::sigset_t>::uninit();
            libc::sigemptyset(none.as_mut_ptr());
            if libc::sigprocmask(libc::SIG_SETMASK, none.as_ptr(), std::ptr::null_mut()) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestartDecision {
    RestartAfterMs(u64),
    GiveUp,
}

#[derive(Debug, Clone)]
pub struct ManagedDaemon {
    pub name: String,
    pub restarts: u32,
    pub max_restarts: u32,
    pub base_backoff_ms: u64,
    pub max_backoff_ms: u64,
}

impl ManagedDaemon {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            restarts: 0,
            max_restarts: 5,
            base_backoff_ms: 200,
            max_backoff_ms: 10_000,
        }
    }

    pub fn on_crash(&mut self) -> RestartDecision {
        if self.restarts >= self.max_restarts {
            return RestartDecision::GiveUp;
        }
        let delay = self
            .base_backoff_ms
            .saturating_mul(1u64 << self.restarts.min(10))
            .min(self.max_backoff_ms);
        self.restarts += 1;
        RestartDecision::RestartAfterMs(delay)
    }

    /// Resets crash counter once the daemon stays healthy for a stability window.
    pub fn on_stable_uptime(&mut self, uptime_secs: u64) {
        if uptime_secs >= 30 {
            self.restarts = 0;
        }
    }
}

pub fn default_shell_daemons() -> Vec<ManagedDaemon> {
    vec![
        ManagedDaemon::new("nexus-taskbar"),
        ManagedDaemon::new("nexus-notifications"),
        ManagedDaemon::new("nexus-control-center"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_backoff_and_circuit_breaker() {
        let mut d = ManagedDaemon::new("nexus-taskbar");
        assert_eq!(d.on_crash(), RestartDecision::RestartAfterMs(200));
        assert_eq!(d.on_crash(), RestartDecision::RestartAfterMs(400));
        assert_eq!(d.on_crash(), RestartDecision::RestartAfterMs(800));
        assert_eq!(d.on_crash(), RestartDecision::RestartAfterMs(1600));
        assert_eq!(d.on_crash(), RestartDecision::RestartAfterMs(3200));
        assert_eq!(d.on_crash(), RestartDecision::GiveUp);
    }

    #[test]
    fn stability_window_resets_counter() {
        let mut d = ManagedDaemon::new("nexus-taskbar");
        d.on_crash();
        d.on_crash();
        d.on_stable_uptime(10);
        assert_eq!(d.restarts, 2);
        d.on_stable_uptime(30);
        assert_eq!(d.restarts, 0);
        assert_eq!(d.on_crash(), RestartDecision::RestartAfterMs(200));
    }

    #[test]
    fn backoff_caps_and_default_daemons() {
        let mut d = ManagedDaemon::new("svc");
        d.max_restarts = 20;
        d.max_backoff_ms = 1000;
        for _ in 0..10 {
            if let RestartDecision::RestartAfterMs(ms) = d.on_crash() {
                assert!(ms <= 1000);
            }
        }
        assert_eq!(default_shell_daemons().len(), 3);
    }
}
