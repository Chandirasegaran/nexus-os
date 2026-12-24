//! The off switches for camera, microphone and location, as the desktop sees
//! them. The helper service does the work (`daemon::privacy`); what is off is
//! kept in files anybody may read.

use futures_lite::{FutureExt, StreamExt};
use serde::{Deserialize, Serialize};
use zbus::{MatchRule, message::Type};

use crate::{
    Handle, dbus,
    helper::{BUS_NAME, BUS_PATH},
};

pub const STATE_DIR: &str = "/var/lib/nexus/privacy";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Device {
    Camera,
    Microphone,
    Location,
}

impl Device {
    /// Its file under [`STATE_DIR`]; there while it is off.
    pub fn file(self) -> &'static str {
        match self {
            Self::Camera => "camera-off",
            Self::Microphone => "microphone-off",
            Self::Location => "location-off",
        }
    }

    pub fn is_off(self) -> bool {
        std::path::Path::new(STATE_DIR).join(self.file()).exists()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct State {
    /// The helper is installed.
    pub available: bool,
    pub camera_off: bool,
    pub microphone_off: bool,
    pub location_off: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Command {
    Set { device: Device, off: bool },
}

fn read() -> State {
    State {
        available: std::path::Path::new(crate::helper::HELPER).exists(),
        camera_off: Device::Camera.is_off(),
        microphone_off: Device::Microphone.is_off(),
        location_off: Device::Location.is_off(),
    }
}

async fn set(conn: &zbus::Connection, device: Device, off: bool) -> Result<(), String> {
    let method = match device {
        Device::Camera => "SetCameraOff",
        Device::Microphone => "SetMicrophoneOff",
        Device::Location => "SetLocationOff",
    };
    conn.call_method(Some(BUS_NAME), BUS_PATH, Some(BUS_NAME), method, &(off,))
        .await
        .map(|_| ())
        .map_err(|e| dbus::reason(&e))
}

async fn restart_sound() {
    let mut command = std::process::Command::new("systemctl");
    command.args(["--user", "--no-block", "try-restart", "wireplumber.service"]);
    let _ = crate::helper::run(command, None).await;
}

enum Input {
    Command(Command),
    Changed,
    Closed,
}

pub fn start() -> Handle<State, Command, Event> {
    crate::spawn("privacy", async |hub, commands, _| {
        hub.publish(read());
        let conn = dbus::connect(true).await;
        // Another program's change. Listening does not start the service.
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface(BUS_NAME)
            .and_then(|r| r.member("PrivacyChanged"))
            .map(|r| r.build());
        let mut signals = match rule {
            Ok(rule) => dbus::signals(&conn, rule).await.ok(),
            Err(_) => None,
        };
        loop {
            let command = async { commands.recv().await.map_or(Input::Closed, Input::Command) };
            let changed = async {
                match &mut signals {
                    Some(s) => {
                        let _ = s.next().await;
                        Input::Changed
                    }
                    None => std::future::pending().await,
                }
            };
            match command.or(changed).await {
                Input::Command(Command::Set { device, off }) => {
                    match set(&conn, device, off).await {
                        Err(message) => hub.event(Event::Failed { message }),
                        // The sound server looks at a card when it appears;
                        // it has to look again to find the microphone.
                        Ok(()) if device == Device::Microphone && !off => restart_sound().await,
                        Ok(()) => {}
                    }
                    hub.publish(read());
                }
                Input::Changed => {
                    hub.publish(read());
                }
                Input::Closed => break,
            }
        }
    })
}
