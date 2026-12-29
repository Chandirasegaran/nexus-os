//! What can be installed now, read as a normal user. apt's own `upgrade`
//! decides, so a version that is being rolled out slowly is offered only to
//! the computers whose turn it is.

use super::{PACKAGE, news, origin};
use crate::{
    Change, Plan,
    apt::{installed, read},
    base_name,
    work::{Job, Work},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct System {
    pub version: String,
    /// What has to be downloaded.
    pub bytes: u64,
    pub security: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    /// The installed NexusOS; empty where there is no package.
    pub current: String,
    pub system: Option<System>,
    /// Debian, Firefox and the rest.
    pub others: Vec<Change>,
    /// Those of them for which a Debian security fix waits.
    pub security: Vec<String>,
    /// Those of them the switch covers, with the version it would install.
    pub fixes: Vec<(String, String)>,
    /// What has to be downloaded for all of it.
    pub bytes: u64,
    /// Why it will not be done.
    pub refused: Option<String>,
}

impl Offer {
    pub fn is_empty(&self) -> bool {
        self.system.is_none() && self.others.is_empty()
    }
}

/// `apt-get --print-uris`: `'url' file size hash`.
pub fn sizes(text: &str) -> Vec<(String, u64)> {
    text.lines()
        .filter_map(|l| {
            let rest = l.strip_prefix('\'')?;
            let (_, rest) = rest.split_once("' ")?;
            let mut words = rest.split_whitespace();
            let name = words.next()?.split('_').next()?.to_owned();
            Some((name, words.next()?.parse().ok()?))
        })
        .collect()
}

pub fn make(current: &str, plan: &Plan, sizes: &[(String, u64)], notes: &[news::Release]) -> Offer {
    let mut others = Vec::new();
    let mut system = None;
    for c in &plan.install {
        let name = base_name(&c.name);
        if name == PACKAGE {
            let version = c.new.clone().unwrap_or_default();
            system = Some(System {
                bytes: sizes
                    .iter()
                    .filter(|s| s.0.starts_with(PACKAGE))
                    .map(|s| s.1)
                    .sum(),
                security: news::between(notes, current, &version)
                    .iter()
                    .any(|r| r.security),
                version,
            });
        } else {
            others.push(c.clone());
        }
    }
    Offer {
        current: current.to_owned(),
        system,
        others,
        security: Vec::new(),
        fixes: Vec::new(),
        bytes: sizes.iter().map(|s| s.1).sum(),
        refused: plan.refused.clone(),
    }
}

/// What apt would upgrade now.
pub fn offer() -> Result<Offer, String> {
    let current = installed()
        .map_err(|e| e.to_string())?
        .get(PACKAGE)
        .map(|p| p.version.clone())
        .unwrap_or_default();
    let plan = Work::default()
        .plan(&Job::Update(Vec::new()))
        .map_err(|e| e.to_string())?;
    let uris = if plan.install.is_empty() {
        String::new()
    } else {
        read(
            "/usr/bin/apt-get",
            &[
                "--print-uris",
                "-y",
                "-qq",
                "-o",
                "Debug::NoLocking=1",
                "upgrade",
                "--with-new-pkgs",
            ],
        )
        .unwrap_or_default()
    };
    let mut offer = make(&current, &plan, &sizes(&uris), &news::offered());
    mark(&mut offer).map_err(|e| e.to_string())?;
    Ok(offer)
}

/// Ask apt where the others come from.
fn mark(offer: &mut Offer) -> crate::Result<()> {
    let waiting = || offer.others.iter().filter(|c| c.old.is_some());
    let (sources, packages) = origin::ask(waiting().map(|c| c.name.as_str()))?;
    let security = waiting()
        .filter(|c| packages.get(&c.name).is_some_and(|p| p.security(&sources)))
        .map(|c| c.name.clone())
        .collect();
    let fixes = waiting()
        .filter_map(|c| {
            let version = packages.get(&c.name)?.by_itself(&sources)?;
            Some((c.name.clone(), version.to_owned()))
        })
        .collect();
    (offer.security, offer.fixes) = (security, fixes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_is_told_apart() {
        let plan = crate::parse_simulation(
            "Inst nexusos [0.1.0] (0.1.2 NexusOS:stable [amd64])\nInst vlc [1] (2 Debian [amd64])\n",
        );
        let sizes = sizes(
            "'mirror+file:/m/pool/v0.1.2/nexusos-0.1.2.deb' nexusos_0.1.2_amd64.deb 1000 SHA256:x\n'http://d/vlc.deb' vlc_2_amd64.deb 20 SHA256:y\n",
        );
        let notes = news::parse("# NexusOS 0.1.1\nA.\nSecurity: yes.\n# NexusOS 0.1.2\nB.\n");
        let o = make("0.1.0", &plan, &sizes, &notes);
        let s = o.system.unwrap();
        // A security fix in a skipped version counts.
        assert!(s.security && s.bytes == 1000 && s.version == "0.1.2");
        assert_eq!(o.others.len(), 1);
        assert_eq!(o.bytes, 1020);
    }
}
