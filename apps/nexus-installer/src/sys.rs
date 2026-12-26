//! Running programs (never through a shell), the log, and mounts.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use zeroize::Zeroizing;

static LOG: Mutex<Option<(File, String)>> = Mutex::new(None);

pub fn open_log(path: &str) -> std::io::Result<()> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    *LOG.lock().unwrap() = Some((file, path.to_string()));
    Ok(())
}

pub fn log_path() -> Option<String> {
    LOG.lock().unwrap().as_ref().map(|(_, p)| p.clone())
}

pub fn log(line: &str) {
    if let Some((file, _)) = LOG.lock().unwrap().as_mut() {
        let _ = writeln!(file, "{line}");
    }
}

pub struct Output {
    pub code: i32,
    /// stdout followed by stderr.
    pub text: String,
    pub stdout: String,
}

fn command(args: &[&str]) -> Command {
    let mut cmd = Command::new(args[0]);
    // A fixed environment: parsers rely on English output.
    cmd.args(&args[1..])
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LANG", "C.UTF-8")
        .env("LC_ALL", "C.UTF-8")
        .env("HOME", "/root")
        .env("DEBIAN_FRONTEND", "noninteractive");
    cmd
}

/// Runs a program. `input` goes to stdin and is never logged.
pub fn output(args: &[&str], input: Option<&[u8]>) -> Result<Output, String> {
    output_of(command(args), args, input)
}

/// Keeps the writes of `ntfsresize` in their order on the disk
/// (`crates/nexus-write-order`).
const WRITE_ORDER: &str = "/usr/lib/nexusos/libnexus_write_order.so";

/// Runs `ntfsresize` with its writes kept in order. Fails when the library was
/// not loaded: the loader only warns and goes on without it.
pub fn in_order(args: &[&str], input: Option<&[u8]>) -> Result<(), String> {
    let mut cmd = command(args);
    cmd.env("LD_PRELOAD", WRITE_ORDER);
    let out = output_of(cmd, args, input)?;
    if !out.text.lines().any(|l| l == "nexus-write-order: on") {
        return Err(format!("{WRITE_ORDER} could not be loaded"));
    }
    judged(out, args).map(|_| ())
}

fn output_of(mut cmd: Command, args: &[&str], input: Option<&[u8]>) -> Result<Output, String> {
    log(&format!("$ {}", args.join(" ")));
    let mut child = cmd
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", args[0]))?;
    if let (Some(data), Some(mut stdin)) = (input, child.stdin.take()) {
        // A program that exits early closes the pipe; its status says why.
        let _ = stdin.write_all(data);
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("{}: {e}", args[0]))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let text = format!("{stdout}{}", String::from_utf8_lossy(&out.stderr));
    let code = out.status.code().unwrap_or(-1);
    // Progress bars redraw with '\r'; keep the log readable.
    for line in text.split('\n') {
        let line = line.rsplit('\r').find(|s| !s.is_empty()).unwrap_or("");
        if !line.is_empty() {
            log(&format!("  {line}"));
        }
    }
    log(&format!("  -> exit {code}"));
    Ok(Output { code, text, stdout })
}

fn checked(args: &[&str], input: Option<&[u8]>) -> Result<String, String> {
    judged(output(args, input)?, args)
}

fn judged(out: Output, args: &[&str]) -> Result<String, String> {
    if out.code == 0 {
        return Ok(out.stdout);
    }
    let lines: Vec<&str> = out.text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(4)..].join(" | ");
    Err(format!(
        "{} failed (exit {}): {tail}",
        args.join(" "),
        out.code
    ))
}

pub fn run(args: &[&str]) -> Result<String, String> {
    checked(args, None)
}

pub fn run_in(args: &[&str], input: &[u8]) -> Result<String, String> {
    checked(args, Some(input))
}

/// `user:password` for chpasswd, wiped after use.
pub fn secret_line(prefix: &str, secret: &str) -> Zeroizing<Vec<u8>> {
    Zeroizing::new([prefix.as_bytes(), secret.as_bytes(), b"\n"].concat())
}

pub fn read_stdin() -> Result<Zeroizing<String>, String> {
    let mut buf = Zeroizing::new(String::with_capacity(4096));
    std::io::stdin()
        .take(4096)
        .read_to_string(&mut buf)
        .map_err(|e| format!("cannot read stdin: {e}"))?;
    Ok(buf)
}

/// Unmounts (newest first) and closes the encrypted volume when dropped.
/// The CLI also runs in a private mount namespace, so even a killed installer
/// leaves no mounts behind.
#[derive(Default)]
pub struct Mounts {
    points: Vec<String>,
    pub mappers: Vec<String>,
}

impl Mounts {
    pub fn mount(&mut self, args: &[&str], at: &str) -> Result<(), String> {
        std::fs::create_dir_all(at).map_err(|e| format!("cannot create {at}: {e}"))?;
        let mut full = vec!["mount"];
        full.extend_from_slice(args);
        full.push(at);
        run(&full)?;
        self.points.push(at.to_string());
        Ok(())
    }
}

impl Drop for Mounts {
    fn drop(&mut self) {
        while let Some(at) = self.points.pop() {
            if run(&["umount", "--recursive", &at]).is_err() {
                let _ = run(&["umount", "--recursive", "--lazy", &at]);
            }
        }
        while let Some(name) = self.mappers.pop() {
            let _ = run(&["udevadm", "settle"]);
            let _ = run(&["cryptsetup", "close", &name]);
        }
    }
}
