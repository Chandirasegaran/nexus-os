//! The small system service that writes the colours. It accepts two colours
//! and nothing else, from the person at the computer (polkit), at most once a
//! second.

use super::log;
use crate::colours::{Background, Colours, Rgb};
use crate::image;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::zvariant::Value;

pub const NAME: &str = "org.nexusos.Splash1";
pub const PATH: &str = "/org/nexusos/Splash1";
const ACTION: &str = "org.nexusos.splash.set-colours";

/// Writes the colours for the next shutdown and into the start-up image that an
/// installed system's boot menu loads.
pub fn store(colours: &Colours) -> std::io::Result<()> {
    std::fs::create_dir_all("/var/lib/nexus")?;
    image::write_atomic(Path::new(crate::CONF), colours.to_conf().as_bytes())?;
    if Path::new("/boot").is_dir() {
        let times = std::fs::read_to_string(crate::TIMES)
            .ok()
            .filter(|t| crate::progress::Times::parse(t).is_some());
        image::write_atomic(
            Path::new(crate::BOOT_IMAGE),
            &image::cpio(&colours.to_conf(), times.as_deref()),
        )?;
    }
    if Path::new("/boot").is_dir() {
        crate::grub::write(Path::new(crate::grub::DIR), colours, true)?;
    }
    Ok(())
}

struct Splash {
    /// Time of the last request.
    heard: Arc<Mutex<Instant>>,
    written: Mutex<Option<Instant>>,
}

#[zbus::interface(name = "org.nexusos.Splash1")]
impl Splash {
    /// `accent` is `#RRGGBB`; `background` is `follow`, `black`, `green` or
    /// `#RRGGBB`.
    async fn set_colours(
        &self,
        accent: &str,
        background: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> zbus::fdo::Result<()> {
        use zbus::fdo::Error;
        *self
            .heard
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Instant::now();
        let (Some(accent), Some(background)) = (Rgb::parse(accent), Background::parse(background))
        else {
            return Err(Error::InvalidArgs("expected two colours".into()));
        };
        let sender = header
            .sender()
            .ok_or_else(|| Error::AccessDenied("no sender".into()))?;
        let subject = (
            "system-bus-name",
            HashMap::from([("name", Value::from(sender.as_str()))]),
        );
        let reply = bus
            .call_method(
                Some("org.freedesktop.PolicyKit1"),
                "/org/freedesktop/PolicyKit1/Authority",
                Some("org.freedesktop.PolicyKit1.Authority"),
                "CheckAuthorization",
                &(subject, ACTION, HashMap::<&str, &str>::new(), 0u32, ""),
            )
            .await
            .map_err(|e| Error::AccessDenied(format!("polkit: {e}")))?;
        let (allowed, _, _): (bool, bool, HashMap<String, String>) = reply
            .body()
            .deserialize()
            .map_err(|e| Error::AccessDenied(format!("polkit: {e}")))?;
        if !allowed {
            return Err(Error::AccessDenied(
                "only for the person at this computer".into(),
            ));
        }
        {
            let mut written = self
                .written
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if written.is_some_and(|w| w.elapsed() < Duration::from_secs(1)) {
                return Err(Error::LimitsExceeded("try again in a second".into()));
            }
            *written = Some(Instant::now());
        }
        store(&Colours::new(accent, background)).map_err(|e| Error::Failed(e.to_string()))
    }

    /// Accent, ring and background as `#RRGGBB`.
    fn get_colours(&self) -> (String, String, String) {
        let c = Colours::system();
        (c.accent.hex(), c.ring.hex(), c.background.hex())
    }
}

/// Serves until nothing has asked for 30 s; D-Bus starts it again.
pub fn run() -> zbus::Result<()> {
    let heard = Arc::new(Mutex::new(Instant::now()));
    let splash = Splash {
        heard: heard.clone(),
        written: Mutex::new(None),
    };
    let _bus = zbus::blocking::connection::Builder::system()?
        .serve_at(PATH, splash)?
        .name(NAME)?
        .build()?;
    log("colour service started");
    while heard
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .elapsed()
        < Duration::from_secs(30)
    {
        std::thread::sleep(Duration::from_secs(1));
    }
    Ok(())
}
