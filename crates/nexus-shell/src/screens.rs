//! The monitors as the shell sees them: the four Win+P choices, the change
//! that waits to be kept, and the layouts remembered for each set.

use nexus_ipc::{OutputInfo, OutputSetting, Request};
use nexus_system::screens::{self, Layout, Mode, Monitor, Projection, Store, Undo};
use std::time::Instant;

pub fn monitors(outputs: &[OutputInfo]) -> Vec<Monitor> {
    let mode = |m: &nexus_ipc::Mode| Mode {
        width: m.width,
        height: m.height,
        refresh: m.refresh,
    };
    outputs
        .iter()
        .map(|o| Monitor {
            name: o.name.clone(),
            identity: [&o.make, &o.model, &o.serial]
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            enabled: o.enabled,
            x: o.rect.x,
            y: o.rect.y,
            scale: o.scale,
            mode: o.mode.as_ref().map(mode),
            modes: o.modes.iter().map(mode).collect(),
            mirror_of: o.mirror_of.clone(),
            transform: o.transform.clone(),
            primary: o.primary,
            hdr: o.hdr.on,
            sdr_nits: (o.hdr.sdr_nits > 0).then_some(o.hdr.sdr_nits),
        })
        .collect()
}

fn request(layout: &Layout) -> Request {
    Request::ConfigureOutputs {
        outputs: layout
            .iter()
            .map(|s| OutputSetting {
                name: s.name.clone(),
                enabled: s.enabled,
                x: s.x,
                y: s.y,
                scale: s.scale,
                mode: s.mode.map(|m| nexus_ipc::Mode {
                    width: m.width,
                    height: m.height,
                    refresh: m.refresh,
                }),
                mirror_of: s.mirror_of.clone(),
                transform: Some(s.transform.clone()),
                primary: s.primary,
                hdr: s.hdr,
                sdr_nits: s.sdr_nits,
            })
            .collect(),
    }
}

pub struct Screens {
    pub monitors: Vec<Monitor>,
    store: Store,
    /// Where `store` is, when not the usual place.
    path: Option<std::path::PathBuf>,
    undo: Undo,
    set: String,
}

impl Default for Screens {
    fn default() -> Self {
        Self {
            monitors: Vec::new(),
            store: Store::load(None),
            path: None,
            undo: Undo::default(),
            set: String::new(),
        }
    }
}

impl Screens {
    /// The compositor's list changed. Returns a request when a remembered
    /// layout for this set of monitors is to be brought back.
    pub fn update(&mut self, outputs: &[OutputInfo]) -> Option<Request> {
        self.monitors = monitors(outputs);
        let set = screens::set_key(&self.monitors);
        if set == self.set {
            return None;
        }
        self.set = set;
        // Settings remembers layouts too.
        self.store = Store::load(self.path.clone());
        // A change waiting to be kept was about other monitors.
        self.undo = Undo::default();
        let layout = self.store.get(&self.monitors)?;
        (*layout != screens::current(&self.monitors)).then(|| request(layout))
    }

    pub fn shown(&self) -> Option<Projection> {
        screens::projection_of(&self.monitors)
    }

    /// Try a choice. `None` when it is what there is already.
    pub fn choose(&mut self, projection: Projection, now: Instant) -> Option<Request> {
        let wanted = screens::arrange(&self.monitors, projection);
        if wanted.is_empty() || Some(projection) == self.shown() {
            return None;
        }
        let layout = self.undo.apply(&self.monitors, wanted, now);
        Some(request(&layout))
    }

    /// When the change waiting to be kept goes back by itself.
    pub fn deadline(&self) -> Option<Instant> {
        self.undo.deadline()
    }

    pub fn keep(&mut self) {
        let Some(layout) = self.undo.confirm() else {
            return;
        };
        self.store = Store::load(self.path.clone());
        if let Err(err) = self.store.put(&self.monitors, layout) {
            eprintln!("nexus-shell: screen layout not remembered: {err}");
        }
    }

    pub fn revert(&mut self) -> Option<Request> {
        self.undo.revert().map(|l| request(&l))
    }

    pub fn expire(&mut self, now: Instant) -> Option<Request> {
        self.undo.expire(now).map(|l| request(&l))
    }

    /// Forget a change the compositor refused.
    pub fn refused(&mut self) {
        self.undo = Undo::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_ipc::Rect;

    fn output(name: &str, x: i32) -> OutputInfo {
        OutputInfo {
            name: name.into(),
            rect: Rect {
                x,
                y: 0,
                w: 1280,
                h: 800,
            },
            scale: 1.0,
            enabled: true,
            mode: Some(nexus_ipc::Mode {
                width: 1280,
                height: 800,
                refresh: 60_000,
            }),
            ..OutputInfo::default()
        }
    }

    #[test]
    fn a_choice_waits_and_goes_back_in_time() {
        let path =
            std::env::temp_dir().join(format!("nexus-shell-screens-{}.json", std::process::id()));
        let mut s = Screens {
            monitors: Vec::new(),
            store: Store::load(Some(path.clone())),
            path: Some(path),
            undo: Undo::default(),
            set: String::new(),
        };
        s.update(&[output("A", 0), output("B", 1280)]);
        let now = Instant::now();
        assert!(s.choose(Projection::Extend, now).is_none(), "already so");
        let Some(Request::ConfigureOutputs { outputs }) = s.choose(Projection::ThisOnly, now)
        else {
            panic!("no request");
        };
        assert!(outputs.iter().any(|o| !o.enabled));
        assert!(s.expire(now).is_none());
        assert!(s.expire(now + screens::UNDO).is_some());
        assert!(s.deadline().is_none());
    }
}
