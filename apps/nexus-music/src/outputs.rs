//! Tells when headphones are pulled out or a headset goes away.

use futures_lite::future::block_on;
use nexus_system::audio::{Kind, kind_of};
use nexus_system::pulse::{Incoming, Pulse};
use pulseaudio::protocol::{self as pa, Command};

/// The default output: its name, port, and whether only one person hears it.
type Output = (String, bool);

async fn current(pulse: &mut Pulse) -> std::io::Result<Option<Output>> {
    let server: pa::ServerInfo = pulse.request(&Command::GetServerInfo).await?;
    let sinks: pa::SinkInfoList = pulse.request(&Command::GetSinkInfoList).await?;
    Ok(sinks
        .into_iter()
        .find(|s| Some(&s.name) == server.default_sink_name.as_ref())
        .map(|s| {
            let port = s.ports.get(s.active_port);
            let text = |k| s.props.get(k).map(|v| String::from_utf8_lossy(v).into_owned());
            let name = s.name.to_string_lossy().into_owned();
            let form = text(pa::Prop::DeviceFormFactor).unwrap_or_default();
            let bus = text(pa::Prop::DeviceBus).unwrap_or_default();
            let kind: Kind = kind_of(
                form.trim_end_matches('\0'),
                bus.trim_end_matches('\0'),
                port.map_or(pa::port_info::PortType::Unknown, |p| p.port_type),
                &name,
            );
            let port = port.map(|p| p.name.to_string_lossy().into_owned()).unwrap_or_default();
            (format!("{name} {port}"), kind.personal())
        }))
}

/// `gone` is called when sound would move from the ears to the room.
pub fn watch(gone: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        if let Err(e) = block_on(async {
            let mut pulse = Pulse::connect("Music").await?;
            pulse
                .act(&Command::Subscribe(pa::SubscriptionMask::SINK | pa::SubscriptionMask::SERVER))
                .await?;
            let mut was = current(&mut pulse).await?;
            loop {
                if !matches!(pulse.next().await?, Incoming::Changed(_)) {
                    continue;
                }
                while pulse.try_next().is_some() {}
                let is = current(&mut pulse).await?;
                if left(was.as_ref(), is.as_ref()) {
                    gone();
                }
                was = is;
            }
            #[allow(unreachable_code)]
            std::io::Result::Ok(())
        }) {
            // Sound server may not exist in headless test environments.
            eprintln!("music: output watch stopped: {e}");
        }
    });
}

fn left(was: Option<&Output>, is: Option<&Output>) -> bool {
    was.is_some_and(|w| w.1 && is.is_none_or(|i| i.0 != w.0 && !i.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_leaving_the_ears_pauses() {
        let ears = ("a".to_owned(), true);
        let room = ("b".to_owned(), false);
        let other = ("c".to_owned(), true);
        assert!(left(Some(&ears), Some(&room)) && left(Some(&ears), None));
        assert!(!left(Some(&room), Some(&ears)) && !left(Some(&ears), Some(&other)));
        assert!(!left(Some(&ears), Some(&ears)) && !left(None, Some(&room)));
    }
}
