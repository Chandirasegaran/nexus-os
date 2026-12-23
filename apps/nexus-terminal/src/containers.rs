//! Docker, Podman and Distrobox containers, through their command lines.
//! Every command is an argument list; no shell reads a container's name.

use serde::{Deserialize, Serialize};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Docker,
    Podman,
    Distrobox,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Container {
    pub engine: Engine,
    pub name: String,
}

impl Engine {
    pub fn program(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
            Self::Distrobox => "distrobox",
        }
    }
}

/// Names the engines themselves allow; in particular nothing starting with "-".
pub fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.len() <= 255
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

impl Container {
    pub fn enter(&self) -> Option<Vec<String>> {
        if !valid_name(&self.name) {
            return None;
        }
        let args: &[&str] = match self.engine {
            Engine::Docker | Engine::Podman => {
                &["exec", "--interactive", "--tty", &self.name, "sh"]
            }
            Engine::Distrobox => &["enter", &self.name],
        };
        Some(
            std::iter::once(self.engine.program())
                .chain(args.iter().copied())
                .map(String::from)
                .collect(),
        )
    }
}

fn parse(engine: Engine, out: &str) -> Vec<Container> {
    let names: Vec<&str> = match engine {
        Engine::Docker | Engine::Podman => out.lines().map(str::trim).collect(),
        // "ID | NAME | STATUS | IMAGE" with a header line.
        Engine::Distrobox => out
            .lines()
            .skip(1)
            .filter_map(|l| l.split('|').nth(1).map(str::trim))
            .collect(),
    };
    names
        .into_iter()
        .filter(|n| valid_name(n))
        .map(|n| Container {
            engine,
            name: n.into(),
        })
        .collect()
}

/// Every running container the installed engines report.
pub fn list() -> Vec<Container> {
    let mut all = Vec::new();
    for engine in [Engine::Docker, Engine::Podman, Engine::Distrobox] {
        let args: &[&str] = match engine {
            Engine::Distrobox => &["list", "--no-color"],
            _ => &["ps", "--format", "{{.Names}}"],
        };
        if let Ok(out) = Command::new(engine.program()).args(args).output()
            && out.status.success()
        {
            all.extend(parse(engine, &String::from_utf8_lossy(&out.stdout)));
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked_and_commands_are_lists() {
        assert!(valid_name("web-1.a_b"));
        for bad in ["", "-rm", "a b", "a;rm -rf /", "$(x)"] {
            assert!(!valid_name(bad), "{bad}");
        }
        let c = Container {
            engine: Engine::Podman,
            name: "box".into(),
        };
        assert_eq!(
            c.enter().unwrap(),
            ["podman", "exec", "--interactive", "--tty", "box", "sh"]
        );
        let c = Container {
            engine: Engine::Docker,
            name: "--privileged".into(),
        };
        assert!(c.enter().is_none());
        let out = "ID | NAME | STATUS\nabc | fedora | Up\n";
        assert_eq!(parse(Engine::Distrobox, out)[0].name, "fedora");
    }
}
