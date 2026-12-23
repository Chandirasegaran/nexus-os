//! `org.freedesktop.impl.portal.Screenshot`.

use crate::frontend::{self, CANCELLED, FAILED, OK, Options, Results, value};
use nexus_portal::{
    Answer, Question, Target, asker,
    capture::{Client, Event, Result},
};
use std::{path::PathBuf, time::Duration};
use zbus::{ObjectServer, message::Header, zvariant::ObjectPath};

pub struct Screenshot;

/// One picture of `target`, as RGBA.
fn grab(client: &mut Client, target: &Target) -> Result<image::RgbaImage> {
    let stream = client.open(target, false)?;
    client.request(stream);
    loop {
        let events = client.wait(None)?;
        if events.contains(&Event::Ready(stream)) {
            break;
        }
        if events.contains(&Event::Stopped(stream)) {
            return Err("nothing to take a picture of".into());
        }
    }
    let (w, h, bgrx) = client.picture(stream).ok_or("no picture")?;
    let rgba = bgrx
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], 255])
        .collect();
    client.close(stream);
    image::RgbaImage::from_raw(w as u32, h as u32, rgba).ok_or_else(|| "bad picture".into())
}

/// Where pictures go: the user's pictures folder.
fn folder() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let dirs = nexus_config::config_dir()
        .and_then(|d| std::fs::read_to_string(d.parent()?.join("user-dirs.dirs")).ok())
        .unwrap_or_default();
    let pictures = dirs
        .lines()
        .find_map(|l| l.strip_prefix("XDG_PICTURES_DIR="))
        .map(|v| v.trim_matches('"'))
        .and_then(|v| match v.strip_prefix("$HOME/") {
            Some(rest) => Some(home.join(rest)),
            None => v.starts_with('/').then(|| PathBuf::from(v)),
        })
        .unwrap_or_else(|| home.join("Pictures"));
    Some(pictures.join("Screenshots"))
}

/// Take `target`, or every screen side by side, and save it as a PNG.
fn take(target: Option<Target>) -> Result<String> {
    let mut client = Client::connect()?;
    let targets = match target {
        Some(t) => vec![t],
        None => client
            .screens()
            .into_iter()
            .map(|s| Target::Screen { name: s.name })
            .collect(),
    };
    let pictures = targets
        .iter()
        .map(|t| grab(&mut client, t))
        .collect::<Result<Vec<_>>>()?;
    let width = pictures.iter().map(|p| p.width()).sum();
    let height = pictures
        .iter()
        .map(|p| p.height())
        .max()
        .ok_or("no screen")?;
    let mut all = image::RgbaImage::new(width, height);
    let mut x = 0;
    for p in &pictures {
        image::imageops::replace(&mut all, p, i64::from(x), 0);
        x += p.width();
    }
    let dir = folder().ok_or("no home folder")?;
    std::fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("Screenshot %Y-%m-%d %H-%M-%S%.3f");
    let path = dir.join(format!("{stamp}.png"));
    all.save(&path)?;
    let url = path
        .to_str()
        .ok_or("odd path")?
        .bytes()
        .map(|b| match b {
            b'/' | b'-' | b'.' | b'_' | b'~' => char::from(b).to_string(),
            b if b.is_ascii_alphanumeric() => char::from(b).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect::<String>();
    Ok(format!("file://{url}"))
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Screenshot")]
impl Screenshot {
    #[allow(clippy::too_many_arguments)] // the portal's own signature
    async fn screenshot(
        &self,
        handle: ObjectPath<'_>,
        app_id: &str,
        _parent_window: &str,
        options: Options<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        let interactive = frontend::option_bool(&options, "interactive");
        let asked_before = frontend::option_bool(&options, "permission_store_checked");
        let mut target = None;
        if interactive || !asked_before {
            let who = asker::identify(bus, app_id, handle.as_str()).await;
            let question = if interactive {
                Question::Source {
                    app_id: who.app_id,
                    name: who.name,
                    screens: true,
                    windows: true,
                    remember: false,
                    picture: true,
                }
            } else {
                Question::Permission {
                    name: who.name.clone(),
                    title: "Take a picture of the screen?".into(),
                    subtitle: format!("{} wants a screenshot.", who.name),
                    body: "Everything on your screens would be in it.".into(),
                    grant: "Allow".into(),
                    deny: "Don't allow".into(),
                }
            };
            let answer = frontend::with_request(server, &handle, async |asking| {
                frontend::ask(&asking, &question).await
            })
            .await;
            match answer {
                Some(Answer::Source { target: t, .. }) => target = Some(t),
                Some(Answer::Yes) => {}
                None => return (CANCELLED, Results::new()),
            }
        }
        let asked = interactive || !asked_before;
        let taken = blocking::unblock(move || {
            // Let our window finish closing before the picture.
            if asked {
                std::thread::sleep(Duration::from_millis(400));
            }
            take(target)
        })
        .await;
        match taken {
            Ok(uri) => {
                let mut results = Results::new();
                if let Some(v) = value(uri) {
                    results.insert("uri", v);
                }
                (OK, results)
            }
            Err(err) => {
                eprintln!("no screenshot: {err}");
                (FAILED, Results::new())
            }
        }
    }

    #[allow(clippy::too_many_arguments)] // the portal's own signature
    async fn pick_color(
        &self,
        _handle: ObjectPath<'_>,
        _app_id: &str,
        _parent_window: &str,
        _options: Options<'_>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> (u32, Results) {
        if !frontend::from_portal(bus, &header).await {
            return (FAILED, Results::new());
        }
        (FAILED, Results::new())
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }
}
