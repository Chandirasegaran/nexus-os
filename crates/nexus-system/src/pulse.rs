//! One connection to pipewire-pulse, speaking the PulseAudio native protocol.
//! A reader thread turns the socket into messages; nothing runs when the
//! server is quiet.

use std::{
    collections::VecDeque,
    ffi::CString,
    io::{self, BufReader, Cursor, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
};

use pulseaudio::protocol::{self, Command, CommandReply, Descriptor, DescriptorFlags};

const CONTROL: u32 = u32::MAX;
/// Larger than any reply we ask for; a guard against a broken peer.
const MAX_FRAME: u32 = 8 * 1024 * 1024;

#[derive(Debug)]
pub enum Incoming {
    /// The whole frame, to be parsed as the reply type we asked for.
    Reply {
        seq: u32,
        frame: Vec<u8>,
    },
    Error {
        seq: u32,
        error: String,
    },
    Changed(protocol::SubscriptionEvent),
    /// A playback stream wants this many bytes.
    Wanted {
        channel: u32,
        bytes: u32,
    },
    /// Samples from a record stream.
    Samples {
        channel: u32,
        data: Vec<u8>,
    },
}

pub struct Pulse {
    socket: UnixStream,
    incoming: async_channel::Receiver<Incoming>,
    /// What arrived while we waited for a reply.
    later: VecDeque<Incoming>,
    pub version: u16,
    seq: u32,
}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

pub fn socket_path() -> Option<PathBuf> {
    pulseaudio::socket_path_from_env()
        .or_else(|| Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("pulse/native")))
}

fn read_frame(reader: &mut impl Read, version: u16) -> io::Result<Incoming> {
    loop {
        let descriptor = protocol::read_descriptor(reader).map_err(other)?;
        if descriptor.length > MAX_FRAME {
            return Err(other("frame too large"));
        }
        let mut payload = vec![0; descriptor.length as usize];
        reader.read_exact(&mut payload)?;
        if descriptor.channel != CONTROL {
            return Ok(Incoming::Samples {
                channel: descriptor.channel,
                data: payload,
            });
        }
        let (seq, command) =
            Command::read_tag_prefixed(&mut Cursor::new(&payload), version).map_err(other)?;
        return Ok(match command {
            Command::Reply => {
                let mut frame = Vec::with_capacity(payload.len() + protocol::DESCRIPTOR_SIZE);
                protocol::write_descriptor(&mut frame, &descriptor).map_err(other)?;
                frame.extend_from_slice(&payload);
                Incoming::Reply { seq, frame }
            }
            Command::Error(e) => Incoming::Error {
                seq,
                error: format!("{e:?}"),
            },
            Command::SubscribeEvent(e) => Incoming::Changed(e),
            Command::Request(r) => Incoming::Wanted {
                channel: r.channel,
                bytes: r.length,
            },
            _ => continue,
        });
    }
}

impl Pulse {
    pub async fn connect(name: &str) -> io::Result<Self> {
        let path = socket_path().ok_or_else(|| other("no sound server socket"))?;
        let socket = UnixStream::connect(path)?;
        let (tx, incoming) = async_channel::bounded(512);
        let reader = socket.try_clone()?;
        let (version_tx, version_rx) = std::sync::mpsc::channel::<u16>();
        std::thread::Builder::new()
            .name("nexus-pulse".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let mut reader = BufReader::new(reader);
                let mut version = protocol::MAX_VERSION;
                let mut first = true;
                while let Ok(message) = read_frame(&mut reader, version) {
                    let answered = matches!(message, Incoming::Reply { .. });
                    if tx.send_blocking(message).is_err() {
                        break;
                    }
                    // The first reply settles the version the rest use.
                    if first && answered {
                        first = false;
                        match version_rx.recv() {
                            Ok(v) => version = v,
                            Err(_) => break,
                        }
                    }
                }
            })?;
        let mut pulse = Self {
            socket,
            incoming,
            later: VecDeque::new(),
            version: protocol::MAX_VERSION,
            seq: 0,
        };
        // The server insists on 256 bytes even when it does not check them.
        let mut cookie = pulseaudio::cookie_path_from_env()
            .and_then(|p| std::fs::read(p).ok())
            .unwrap_or_default();
        cookie.resize(256, 0);
        let auth: protocol::AuthReply = pulse
            .request(&Command::Auth(protocol::AuthParams {
                version: protocol::MAX_VERSION,
                supports_shm: false,
                supports_memfd: false,
                cookie,
            }))
            .await?;
        pulse.version = auth.version.min(protocol::MAX_VERSION);
        let _ = version_tx.send(pulse.version);
        let mut props = protocol::Props::new();
        props.set(
            protocol::Prop::ApplicationName,
            CString::new(name).map_err(other)?,
        );
        props.set(
            protocol::Prop::ApplicationProcessId,
            CString::new(std::process::id().to_string()).map_err(other)?,
        );
        let _: protocol::SetClientNameReply = pulse.request(&Command::SetClientName(props)).await?;
        Ok(pulse)
    }

    pub fn send(&mut self, command: &Command) -> io::Result<u32> {
        self.seq += 1;
        protocol::write_command_message(&mut self.socket, self.seq, command, self.version)
            .map_err(other)?;
        Ok(self.seq)
    }

    async fn wait(&mut self, seq: u32) -> io::Result<Vec<u8>> {
        loop {
            match self.incoming.recv().await.map_err(other)? {
                Incoming::Reply { seq: s, frame } if s == seq => return Ok(frame),
                Incoming::Error { seq: s, error } if s == seq => return Err(other(error)),
                Incoming::Reply { .. } | Incoming::Error { .. } => {}
                event => self.later.push_back(event),
            }
        }
    }

    pub async fn request<T: CommandReply>(&mut self, command: &Command) -> io::Result<T> {
        let seq = self.send(command)?;
        let frame = self.wait(seq).await?;
        protocol::read_reply_message(&mut Cursor::new(frame), self.version)
            .map(|(_, reply)| reply)
            .map_err(other)
    }

    /// A command answered with a bare acknowledgement.
    pub async fn act(&mut self, command: &Command) -> io::Result<()> {
        let seq = self.send(command)?;
        self.wait(seq).await.map(|_| ())
    }

    /// The next thing the server says on its own. Errors when it is gone.
    pub async fn next(&mut self) -> io::Result<Incoming> {
        match self.later.pop_front() {
            Some(event) => Ok(event),
            None => self.incoming.recv().await.map_err(other),
        }
    }

    /// Whatever has already arrived.
    pub fn try_next(&mut self) -> Option<Incoming> {
        self.later
            .pop_front()
            .or_else(|| self.incoming.try_recv().ok())
    }

    /// Samples for a playback stream.
    pub fn write(&mut self, channel: u32, data: &[u8]) -> io::Result<()> {
        let descriptor = Descriptor {
            length: data.len() as u32,
            channel,
            offset: 0,
            flags: DescriptorFlags::empty(),
        };
        protocol::write_descriptor(&mut self.socket, &descriptor).map_err(other)?;
        self.socket.write_all(data)
    }
}

impl Drop for Pulse {
    fn drop(&mut self) {
        // Ends the reader thread.
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }
}

/// Sleep until `path` exists, woken by the file system rather than a timer.
pub async fn wait_for(path: &std::path::Path) {
    use std::os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    };
    loop {
        if path.exists() {
            return;
        }
        // SAFETY: a new descriptor that we own.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return;
        }
        // SAFETY: as above.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let Some(parent) = path.ancestors().skip(1).find(|p| p.is_dir()) else {
            return;
        };
        let Ok(dir) = CString::new(parent.as_os_str().as_bytes()) else {
            return;
        };
        // SAFETY: a valid descriptor and a terminated path.
        let watch = unsafe {
            libc::inotify_add_watch(
                fd.as_raw_fd(),
                dir.as_ptr(),
                libc::IN_CREATE | libc::IN_MOVED_TO,
            )
        };
        let Ok(fd) = async_io::Async::new(fd) else {
            return;
        };
        if watch < 0 || path.exists() {
            return;
        }
        if fd.readable().await.is_err() {
            return;
        }
    }
}
