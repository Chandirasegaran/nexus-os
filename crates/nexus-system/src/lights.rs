//! The lights in the microphone and speaker mute keys: on means muted, for the
//! default input and output, whoever muted it.
//!
//! The kernel only knows the sound card's own switches, not what the sound
//! server does. So the user's session watches the server and tells the root
//! helper "muted: yes or no". Where the kernel already shows that, the light is
//! left to it; else the helper takes the light from its kernel trigger and gives
//! it back when the service stops. Lights are found by the kernel's
//! naming alone (`*::micmute`, `*::mute`), whatever the laptop.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::Duration,
};

use async_io::Timer;
use futures_lite::FutureExt;
use zbus::{MatchRule, message::Type};

use crate::{audio, dbus, helper, uevent};

/// The triggers of the lights we took, by light. Gone after a restart.
pub const HELD: &str = "/run/nexus-system/lights";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    Microphone,
    Speaker,
}

const BOTH: [Light; 2] = [Light::Microphone, Light::Speaker];

impl Light {
    fn suffix(self) -> &'static str {
        match self {
            Light::Microphone => "::micmute",
            Light::Speaker => "::mute",
        }
    }
}

/// Every light of this kind: (name, folder).
fn find(sys: &Path, light: Light) -> Vec<(String, PathBuf)> {
    let mut all: Vec<(String, PathBuf)> = std::fs::read_dir(sys.join("class/leds"))
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let e = e.ok()?;
            Some((e.file_name().into_string().ok()?, e.path()))
        })
        .filter(|(name, _)| name.ends_with(light.suffix()))
        .collect();
    all.sort();
    all
}

/// The trigger in use; the kernel lists all of them and brackets that one.
fn trigger(led: &Path) -> Option<String> {
    let text = std::fs::read_to_string(led.join("trigger")).ok()?;
    let current = match text.split_once('[') {
        Some((_, rest)) => rest.split_once(']')?.0,
        None => text.trim(),
    };
    Some(current.to_string())
}

/// A driver that refuses is reported once and passed over.
fn complain(what: String) {
    static SAID: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    if said.get_or_insert_default().insert(what.clone()) {
        eprintln!("nexus-system: {what}");
    }
}

/// How long the kernel gets to show a change by itself.
const KERNEL: Duration = Duration::from_millis(250);

fn number(file: PathBuf) -> Option<u32> {
    std::fs::read_to_string(file).ok()?.trim().parse().ok()
}

/// Whether the kernel's own trigger shows `muted` by itself.
fn follows(led: &Path, muted: bool) -> bool {
    let shown = || number(led.join("brightness")).is_some_and(|b| (b > 0) == muted);
    if trigger(led).is_none_or(|t| !t.starts_with("audio-")) {
        return false;
    }
    let start = std::time::Instant::now();
    while !shown() {
        if start.elapsed() > KERNEL {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// Root only: light every light of this kind when `muted`. None is no error.
pub fn set(sys: &Path, held: &Path, light: Light, muted: bool) {
    for (name, led) in find(sys, light) {
        if follows(&led, muted) {
            continue;
        }
        if let Some(was) = trigger(&led).filter(|t| t != "none") {
            // Remembered before it is taken, so that it can always go back.
            let kept = held.join(&name);
            if let Err(e) = crate::save(&kept, &was) {
                complain(format!("{name}: its trigger cannot be remembered: {e}"));
                continue;
            }
            if let Err(e) = std::fs::write(led.join("trigger"), "none") {
                complain(format!("{name}: the trigger stays: {e}"));
            }
        }
        let max = number(led.join("max_brightness")).unwrap_or(1);
        let value = if muted { max } else { 0 };
        if let Err(e) = std::fs::write(led.join("brightness"), value.to_string()) {
            complain(format!("{name}: the light cannot be set: {e}"));
        }
    }
}

/// Whether any light is ours now; the helper stays while it is.
pub fn holding(held: &Path) -> bool {
    std::fs::read_dir(held).is_ok_and(|mut all| all.next().is_some())
}

/// Root only: every light goes back to the trigger it had.
pub fn give_back(sys: &Path, held: &Path) {
    for light in BOTH {
        for (name, led) in find(sys, light) {
            let kept = held.join(&name);
            let Ok(was) = std::fs::read_to_string(&kept) else {
                continue;
            };
            if let Err(e) = std::fs::write(led.join("trigger"), was.trim()) {
                complain(format!("{name}: the trigger cannot be given back: {e}"));
            }
        }
    }
    // Also what was kept for a light that has gone.
    let _ = std::fs::remove_dir_all(held);
}

/// What the sound server says, and what the lights were last told.
#[derive(Debug, Default)]
struct Told {
    now: [Option<bool>; 2],
    sent: [Option<bool>; 2],
}

impl Told {
    /// What needs telling. An unknown state leaves its light alone, and a light
    /// that is not there needs no root call.
    fn due(&self, sys: &Path) -> Vec<(Light, bool)> {
        BOTH.into_iter()
            .enumerate()
            .filter_map(|(i, light)| {
                let muted = self.now[i]?;
                (self.sent[i] != Some(muted) && !find(sys, light).is_empty())
                    .then_some((light, muted))
            })
            .collect()
    }

    fn done(&mut self, light: Light, muted: bool) {
        self.sent[light as usize] = Some(muted);
    }
}

/// Muted or not, for the default input and output; `None` when unknown.
fn muted(state: &audio::State) -> [Option<bool>; 2] {
    let of = |all: &[audio::Device]| {
        all.iter()
            .find(|d| state.available && d.default && d.ready())
            .map(|d| d.muted)
    };
    [of(&state.inputs), of(&state.outputs)]
}

enum Wake {
    Heard(Option<[Option<bool>; 2]>),
    /// Woken up, back in front, or a light appeared: tell again.
    Again,
}

/// Feed this every sound state; the lights follow on a thread of their own.
pub struct Follower(async_channel::Sender<[Option<bool>; 2]>);

impl Follower {
    pub fn start() -> Self {
        let (tx, rx) = async_channel::unbounded();
        let spawned = std::thread::Builder::new()
            .name("nexus-lights".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let executor = async_executor::LocalExecutor::new();
                async_io::block_on(executor.run(follow(rx, &executor)));
            });
        if let Err(e) = spawned {
            eprintln!("nexus-system: cannot start the lights thread: {e}");
        }
        Self(tx)
    }

    pub fn hear(&self, state: &audio::State) {
        let _ = self.0.try_send(muted(state));
    }
}

async fn follow(
    heard: async_channel::Receiver<[Option<bool>; 2]>,
    executor: &async_executor::LocalExecutor<'_>,
) {
    let (again, agains) = async_channel::unbounded::<()>();
    let poke = again.clone();
    uevent::watch(executor, &["leds"], move || {
        let _ = poke.try_send(());
    });
    // After sleep, and when this session comes to the front again.
    if let Ok(conn) = zbus::Connection::system().await {
        let sleep = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.login1.Manager")
            .and_then(|b| b.member("PrepareForSleep"))
            .map(|b| b.build());
        if let Ok(rule) = sleep
            && let Ok(stream) = dbus::signals(&conn, rule).await
        {
            dbus::forward(executor, stream, again.clone(), |m| {
                (!m.body().deserialize::<bool>().ok()?).then_some(())
            });
        }
        let session = MatchRule::builder()
            .msg_type(Type::Signal)
            .path_namespace("/org/freedesktop/login1/session")
            .and_then(|b| b.interface("org.freedesktop.DBus.Properties"))
            .map(|b| b.build());
        if let Ok(rule) = session
            && let Ok(stream) = dbus::signals(&conn, rule).await
        {
            dbus::forward(executor, stream, again.clone(), |m| {
                let body = m.body();
                let (_, changed, gone): (
                    &str,
                    std::collections::HashMap<&str, zbus::zvariant::Value<'_>>,
                    Vec<&str>,
                ) = body.deserialize().ok()?;
                (changed.contains_key("Active") || gone.contains(&"Active")).then_some(())
            });
        }
    }
    let sys = Path::new("/sys");
    let mut told = Told::default();
    loop {
        let wake = async { Wake::Heard(heard.recv().await.ok()) }
            .or(async {
                let _ = agains.recv().await;
                Wake::Again
            })
            .await;
        match wake {
            Wake::Heard(Some(now)) => told.now = now,
            Wake::Heard(None) => return,
            Wake::Again => {
                // Several events come together, and drivers need a moment.
                Timer::after(Duration::from_millis(300)).await;
                while agains.try_recv().is_ok() {}
                told.sent = Default::default();
            }
        }
        for (light, muted) in told.due(sys) {
            match helper::ask(&helper::Action::MuteLight { light, muted }).await {
                Ok(_) => told.done(light, muted),
                Err(e) => complain(format!("the {light:?} light: {e:?}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Pretend(PathBuf);

    impl Pretend {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("nx-lights-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("class/leds")).unwrap();
            Pretend(dir)
        }

        fn led(&self, name: &str, trigger: Option<&str>, max: u32) {
            let led = self.0.join("class/leds").join(name);
            std::fs::create_dir_all(&led).unwrap();
            std::fs::write(led.join("brightness"), "7").unwrap();
            std::fs::write(led.join("max_brightness"), format!("{max}\n")).unwrap();
            if let Some(t) = trigger {
                let all = format!("none kbd-capslock [{t}] heartbeat\n");
                std::fs::write(led.join("trigger"), all).unwrap();
            }
        }

        fn read(&self, name: &str, file: &str) -> String {
            std::fs::read_to_string(self.0.join("class/leds").join(name).join(file)).unwrap()
        }
    }

    impl Drop for Pretend {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn every_naming_style_follows_both_states_and_gets_its_trigger_back() {
        let sys = Pretend::new("styles");
        let held = sys.0.join("run");
        // HD-audio codec, a platform driver beside a SOF card, and three makers'.
        let lights = [
            ("hda::micmute", Some("audio-micmute"), 1),
            ("platform::micmute", Some("audio-micmute"), 1),
            ("tpacpi::micmute", None, 1),
            ("asus::micmute", Some("none"), 255),
            ("hp::micmute", Some("audio-micmute"), 3),
        ];
        for (name, trigger, max) in lights {
            sys.led(name, trigger, max);
        }
        sys.led("platform::mute", Some("audio-mute"), 1);

        // "7" is lit: the first change must be one the kernel did not make.
        for muted in [false, true, false, true] {
            set(&sys.0, &held, Light::Microphone, muted);
            for (name, _, max) in lights {
                let wanted = if muted { max } else { 0 };
                assert_eq!(sys.read(name, "brightness"), wanted.to_string(), "{name}");
            }
        }
        assert_eq!(sys.read("hda::micmute", "trigger"), "none");
        // The speaker's light is another matter.
        assert_eq!(sys.read("platform::mute", "brightness"), "7");
        set(&sys.0, &held, Light::Speaker, false);
        assert_eq!(sys.read("platform::mute", "brightness"), "0");

        assert!(holding(&held));
        give_back(&sys.0, &held);
        assert!(!holding(&held));
        for name in ["hda::micmute", "platform::micmute", "hp::micmute"] {
            assert_eq!(sys.read(name, "trigger"), "audio-micmute", "{name}");
        }
        assert_eq!(sys.read("platform::mute", "trigger"), "audio-mute");
        // One that had none is left without.
        assert!(sys.read("asus::micmute", "trigger").contains("[none]"));
    }

    #[test]
    fn a_light_the_kernel_drives_well_is_left_to_it() {
        let sys = Pretend::new("kernel");
        let held = sys.0.join("run");
        // Lit already, as the card's own switch is off too.
        sys.led("platform::micmute", Some("audio-micmute"), 1);
        set(&sys.0, &held, Light::Microphone, true);
        assert!(sys.read("platform::micmute", "trigger").contains("[audio-micmute]"));
        assert!(!holding(&held));
        // The switch did not follow the sound server: now it is ours.
        set(&sys.0, &held, Light::Microphone, false);
        assert_eq!(sys.read("platform::micmute", "trigger"), "none");
        assert_eq!(sys.read("platform::micmute", "brightness"), "0");
        assert!(holding(&held));
    }

    #[test]
    fn other_names_are_never_written_and_no_light_is_no_error() {
        let sys = Pretend::new("names");
        let held = sys.0.join("run");
        set(&sys.0, &held, Light::Microphone, true);
        let others = [
            "input3::capslock",
            "platform:micmute",
            "platform::micmute2",
            "platform::mute_all",
            "micmute",
            "tpacpi::kbd_backlight",
        ];
        for name in others {
            sys.led(name, Some("audio-micmute"), 1);
        }
        for light in BOTH {
            set(&sys.0, &held, light, true);
        }
        for name in others {
            assert_eq!(sys.read(name, "brightness"), "7", "{name}");
            assert!(sys.read(name, "trigger").contains('['), "{name}");
        }
        assert!(!holding(&held));
        // A kernel without any lights at all.
        set(&sys.0.join("nothing"), &held, Light::Speaker, true);
    }

    #[test]
    fn a_light_that_refuses_does_not_stop_the_others() {
        let sys = Pretend::new("refuses");
        sys.led("dell::micmute", None, 1);
        sys.led("huawei::micmute", None, 1);
        let broken = sys.0.join("class/leds/dell::micmute/brightness");
        std::fs::remove_file(&broken).unwrap();
        std::fs::create_dir(&broken).unwrap();
        set(&sys.0, &sys.0.join("run"), Light::Microphone, true);
        assert_eq!(sys.read("huawei::micmute", "brightness"), "1");
    }

    #[test]
    fn the_default_input_decides_at_start_up_and_after_it_changes() {
        let sys = Pretend::new("follow");
        let mic = |name: &str, default: bool, muted: bool| audio::Device {
            name: name.into(),
            default,
            muted,
            ..Default::default()
        };
        let mut state = audio::State {
            available: true,
            inputs: vec![mic("alsa", true, true), mic("usb", false, false)],
            ..Default::default()
        };
        let mut told = Told {
            now: muted(&state),
            ..Told::default()
        };
        // No light yet: nothing is asked of root.
        assert!(told.due(&sys.0).is_empty());
        sys.led("platform::micmute", None, 1);
        // It appears, or this is the sign-in: told once.
        assert_eq!(told.due(&sys.0), [(Light::Microphone, true)]);
        told.done(Light::Microphone, true);
        assert!(told.due(&sys.0).is_empty());
        // The other microphone becomes the default.
        state.inputs = vec![mic("alsa", false, true), mic("usb", true, false)];
        told.now = muted(&state);
        assert_eq!(told.due(&sys.0), [(Light::Microphone, false)]);
        told.done(Light::Microphone, false);
        // The server is gone, or there is no microphone: leave the light alone.
        state.available = false;
        told.now = muted(&state);
        assert!(told.due(&sys.0).is_empty());
        state.available = true;
        state.inputs.clear();
        assert_eq!(muted(&state), [None, None]);
    }
}
