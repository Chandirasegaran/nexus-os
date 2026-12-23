//! The command line, as `x-terminal-emulator` and other programs use it.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub new_window: bool,
    pub new_tab: bool,
    pub working_directory: Option<PathBuf>,
    pub title: Option<String>,
    pub profile: Option<String>,
    /// From `-e`, `-x` or `--`: run as given, never through a shell.
    pub command: Vec<String>,
    pub preferences: bool,
    pub fullscreen: bool,
    pub maximize: bool,
    pub standalone: bool,
}

pub const HELP: &str = "Usage: nexus-terminal [options] [-e command args...]

  -e, -x, --                 run this command (the rest of the line)
  -d, --working-directory=DIR
      --new-window
      --new-tab, --tab
  -T, --title=TITLE
      --profile=NAME
      --preferences
      --fullscreen
      --maximize
  -s, --standalone           do not join a running terminal
      --version
  -h, --help";

pub enum Parsed {
    Run(Box<Request>),
    Print(String),
}

pub fn parse(
    args: impl IntoIterator<Item = String>,
    cwd: Option<PathBuf>,
) -> Result<Parsed, String> {
    let mut r = Request::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match name.as_str() {
            "-e" | "-x" | "--execute" | "--" => {
                r.command = args.by_ref().collect();
                if r.command.is_empty() {
                    return Err(format!("{name} needs a command"));
                }
            }
            "-d" | "--working-directory" => r.working_directory = Some(value()?.into()),
            "-T" | "--title" | "-title" => r.title = Some(value()?),
            "--profile" => r.profile = Some(value()?),
            "--new-window" => r.new_window = true,
            "--new-tab" | "--tab" => r.new_tab = true,
            "--preferences" => r.preferences = true,
            "--fullscreen" => r.fullscreen = true,
            "--maximize" => r.maximize = true,
            "-s" | "--standalone" => r.standalone = true,
            "--version" => {
                return Ok(Parsed::Print(
                    concat!("nexus-terminal ", env!("CARGO_PKG_VERSION")).into(),
                ));
            }
            "-h" | "--help" => return Ok(Parsed::Print(HELP.into())),
            other => return Err(format!("unknown option {other}")),
        }
    }
    // A relative folder means relative to whoever asked.
    if let (Some(dir), Some(cwd)) = (&r.working_directory, &cwd) {
        r.working_directory = Some(cwd.join(dir));
    } else if r.working_directory.is_none() {
        r.working_directory = cwd;
    }
    Ok(Parsed::Run(Box::new(r)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(a: &str) -> Request {
        match parse(a.split(' ').map(String::from), Some("/w".into())) {
            Ok(Parsed::Run(r)) => *r,
            _ => panic!("{a}"),
        }
    }

    #[test]
    fn x_terminal_emulator_forms() {
        let r = run("--title=Logs --working-directory sub -e tail -f a.log");
        assert_eq!(r.command, ["tail", "-f", "a.log"]);
        assert_eq!(r.title.as_deref(), Some("Logs"));
        assert_eq!(r.working_directory, Some("/w/sub".into()));
        assert!(run("--new-tab").new_tab);
        assert_eq!(run("-- ls --new-tab").command, ["ls", "--new-tab"]);
        assert!(parse(["-e".to_string()], None).is_err());
        assert!(parse(["--bogus".to_string()], None).is_err());
    }
}
