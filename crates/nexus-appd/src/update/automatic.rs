//! What of the covered updates can be installed without taking anything else
//! with them, and what the person has undone.

use super::{PACKAGE, origin};
use crate::{
    Plan, Result,
    apt::read,
    package_name,
    work::{Job, Work},
    write_atomic,
};
use std::{collections::HashSet, fs};

/// `name version` a line: versions an undo took back.
const UNDONE: &str = "undone";
/// Far more than anybody undoes.
const MOST: usize = 500;

/// Whether `plan` takes nothing away, and brings in nothing beyond what
/// `already` needs except what `covered` allows.
fn clean(plan: &Plan, already: &HashSet<String>, covered: &dyn Fn(&str, &str) -> bool) -> bool {
    plan.remove.is_empty()
        && plan.refused.is_none()
        && plan.install.iter().all(|c| {
            already.contains(&c.name) || c.new.as_deref().is_some_and(|v| covered(&c.name, v))
        })
}

fn keep_clean<T: Clone>(
    base: Vec<T>,
    fixes: &[T],
    plan: impl Fn(&[T]) -> Option<Plan>,
    covered: &dyn Fn(&Plan) -> HashSet<(String, String)>,
) -> Vec<T> {
    // NexusOS may need what Debian's ordinary archive has, as when asked for.
    let already: HashSet<String> = if base.is_empty() {
        HashSet::new()
    } else {
        plan(&base)
            .map(|p| p.install.into_iter().map(|c| c.name).collect())
            .unwrap_or_default()
    };
    let fine = |chosen: &[T]| {
        plan(chosen).is_some_and(|p| {
            let ok = covered(&p);
            clean(&p, &already, &|n, v| {
                ok.contains(&(n.to_owned(), v.to_owned()))
            })
        })
    };
    let all: Vec<T> = base.iter().chain(fixes).cloned().collect();
    if all.is_empty() || fine(&all) {
        return all;
    }
    // Something does not fit: take them one at a time, and leave that one out.
    let mut chosen = base;
    for one in fixes {
        chosen.push(one.clone());
        if !fine(&chosen) {
            chosen.pop();
        }
    }
    chosen
}

/// Of `plan`, what comes from a source the switch covers.
fn covered(plan: &Plan) -> HashSet<(String, String)> {
    let Ok((sources, packages)) = origin::ask(plan.install.iter().map(|c| c.name.as_str())) else {
        return HashSet::new();
    };
    plan.install
        .iter()
        .filter_map(|c| {
            let version = c.new.as_deref()?;
            packages
                .get(&c.name)?
                .covered(version, &sources)
                .then(|| (c.name.clone(), version.to_owned()))
        })
        .collect()
}

impl Work {
    /// What of `system` and `fixes` to install by itself: nothing that is held,
    /// removes something, or brings in an ordinary update.
    pub(crate) fn without_others(
        &self,
        system: Option<&str>,
        fixes: &[(String, String)],
    ) -> Result<Vec<(String, String)>> {
        let held = read("/usr/bin/apt-mark", &["showhold"])?;
        let held: HashSet<&str> = held.lines().map(str::trim).collect();
        let base = system
            .filter(|_| !held.contains(PACKAGE))
            .map(|v| (PACKAGE.to_owned(), v.to_owned()))
            .into_iter()
            .collect();
        let fixes: Vec<_> = fixes
            .iter()
            .filter(|f| !held.contains(f.0.as_str()))
            .cloned()
            .collect();
        Ok(keep_clean(
            base,
            &fixes,
            |chosen| self.plan(&Job::Fixes(chosen.to_vec())).ok(),
            &covered,
        ))
    }

    /// Versions that were installed and then undone.
    pub(crate) fn undone(&self) -> Vec<(String, String)> {
        fs::read_to_string(self.state.join(UNDONE))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once(' '))
            .map(|(n, v)| (n.to_owned(), v.to_owned()))
            .collect()
    }

    /// Remember what an undo takes back, or it would be back the next night.
    pub(crate) fn remember_undone(
        &self,
        changed: &[(String, String, String)],
    ) -> std::io::Result<()> {
        let mut all = self.undone();
        for (name, _, new) in changed {
            let pair = (name.clone(), new.clone());
            if package_name(crate::base_name(name)) && !all.contains(&pair) {
                all.push(pair);
            }
        }
        let extra = all.len().saturating_sub(MOST);
        all.drain(..extra);
        let text: String = all.iter().map(|(n, v)| format!("{n} {v}\n")).collect();
        write_atomic(&self.state.join(UNDONE), text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Change;

    fn change(name: &str, new: &str) -> Change {
        Change {
            name: name.into(),
            new: Some(new.into()),
            ..Change::default()
        }
    }

    /// `b` needs an ordinary `lib`, `c` would remove something.
    fn plan(chosen: &[&str]) -> Option<Plan> {
        let mut p = Plan::default();
        for name in chosen {
            p.install.push(change(name, "2"));
            match *name {
                "b" | "nexusos" => p.install.push(change("lib", "5")),
                "c" => p.remove.push(change("x", "1")),
                _ => {}
            }
        }
        Some(p)
    }

    fn covered(p: &Plan) -> HashSet<(String, String)> {
        p.install
            .iter()
            .filter(|c| c.name != "lib")
            .map(|c| (c.name.clone(), "2".to_owned()))
            .collect()
    }

    #[test]
    fn what_brings_more_with_it_is_left_out() {
        let pick = |base: &[&'static str], fixes: &[&'static str]| {
            keep_clean(base.to_vec(), fixes, plan, &covered)
        };
        assert_eq!(pick(&[], &["a", "d"]), ["a", "d"]);
        assert_eq!(pick(&[], &["a", "b", "c", "d"]), ["a", "d"]);
        // What NexusOS needs comes with it, and then does not stand in b's way.
        assert_eq!(pick(&["nexusos"], &["a", "b", "c"]), ["nexusos", "a", "b"]);
        assert!(pick(&[], &[]).is_empty());
    }

    #[test]
    fn what_was_undone_is_remembered() {
        let dir = std::env::temp_dir().join(format!("nexus-undone-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let w = Work { state: dir.clone() };
        assert!(w.undone().is_empty());
        let changed = [("openssl".to_owned(), "1".to_owned(), "2".to_owned())];
        w.remember_undone(&changed).unwrap();
        w.remember_undone(&changed).unwrap();
        assert_eq!(w.undone(), [("openssl".to_owned(), "2".to_owned())]);
        fs::remove_dir_all(dir).unwrap();
    }
}
