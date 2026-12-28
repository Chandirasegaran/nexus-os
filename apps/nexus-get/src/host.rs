//! `nexus-get --firefox`: what our add-on talks to, over Firefox's native
//! messaging: a length of four bytes and then JSON, on standard input and
//! output. Every message is untrusted, and nothing of it is logged.

use std::{
    collections::HashMap,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    Lines,
    service::{Job, LONGEST},
};

pub struct Host {
    pub lines: Lines,
    /// The window's socket.
    pub socket: PathBuf,
    /// Start the window, or bring it forward.
    pub open: Box<dyn Fn()>,
}

impl Host {
    /// Of this computer.
    pub fn system() -> Option<Self> {
        Some(Self {
            lines: crate::lines::system(),
            socket: crate::service::socket_path()?,
            open: Box::new(open_window),
        })
    }
}

fn open_window() {
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let spawned = Command::new(program)
        // Our standard output is the protocol, and Firefox ends its host's
        // whole group when it goes.
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    if let Ok(mut child) = spawned {
        std::thread::spawn(move || child.wait());
    }
}

/// The next message; `None` at the end or for one that is too long.
pub fn read(input: &mut impl Read) -> Option<Value> {
    let mut length = [0; 4];
    input.read_exact(&mut length).ok()?;
    let length = u64::from(u32::from_ne_bytes(length));
    if length > LONGEST {
        return None;
    }
    let mut text = vec![0; length as usize];
    input.read_exact(&mut text).ok()?;
    Some(serde_json::from_slice(&text).unwrap_or(Value::Null))
}

pub fn write(output: &mut impl Write, message: &Value) -> io::Result<()> {
    let text = serde_json::to_vec(message)?;
    output.write_all(&(text.len() as u32).to_ne_bytes())?;
    output.write_all(&text)?;
    output.flush()
}

type Out<W> = Arc<Mutex<W>>;

fn tell<W: Write>(output: &Out<W>, id: u64, mut message: Value) {
    message["id"] = id.into();
    let mut output = output.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = write(&mut *output, &message);
}

impl Host {
    /// Until the add-on closes its end.
    pub fn run<W: Write + Send + 'static>(&self, mut input: impl Read, output: W) {
        let output = Arc::new(Mutex::new(output));
        let mut jobs: HashMap<u64, UnixStream> = HashMap::new();
        while let Some(message) = read(&mut input) {
            let id = message["id"].as_u64();
            match (message["type"].as_str(), id) {
                (Some("ask"), Some(id)) => {
                    let boost = (self.lines)().len() >= 2;
                    tell(&output, id, json!({"type": "answer", "boost": boost}));
                }
                (Some("get"), Some(id)) => match self.hand_over(id, &message, &output) {
                    Some(stream) => {
                        jobs.insert(id, stream);
                    }
                    None => tell(&output, id, json!({"type": "refused"})),
                },
                (Some(word @ ("taken" | "cancel")), Some(id)) => {
                    if let Some(stream) = jobs.get_mut(&id) {
                        let _ = writeln!(stream, "{}", json!({"type": word}));
                    }
                }
                (Some("show"), _) => (self.open)(),
                _ => {}
            }
        }
        // Firefox is going: the window hears the end of each, and drops those
        // that were never taken.
        for stream in jobs.values() {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    fn connect(&self) -> Option<UnixStream> {
        if let Ok(stream) = UnixStream::connect(&self.socket) {
            return Some(stream);
        }
        (self.open)();
        let asked = Instant::now();
        while asked.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
            if let Ok(stream) = UnixStream::connect(&self.socket) {
                return Some(stream);
            }
        }
        None
    }

    fn hand_over<W: Write + Send + 'static>(
        &self,
        id: u64,
        message: &Value,
        output: &Out<W>,
    ) -> Option<UnixStream> {
        // Only the fields of a job go on.
        let job: Job = serde_json::from_value(message.clone()).ok()?;
        crate::curl::check_url(&job.url).ok()?;
        let mut stream = self.connect()?;
        writeln!(stream, "{}", serde_json::to_string(&job).ok()?).ok()?;
        let reading = stream.try_clone().ok()?;
        let output = output.clone();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(reading);
            let mut line = String::new();
            loop {
                line.clear();
                if !matches!((&mut reader).take(LONGEST).read_line(&mut line), Ok(1..)) {
                    break;
                }
                let Ok(word) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let last = matches!(
                    word["type"].as_str(),
                    Some("done" | "failed" | "cancelled" | "refused")
                );
                tell(&output, id, word);
                if last {
                    return;
                }
            }
            // The window went without a word.
            tell(&output, id, json!({"type": "failed"}));
        });
        Some(stream)
    }
}
