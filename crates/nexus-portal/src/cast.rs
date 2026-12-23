//! One running share: a thread that takes pictures from the compositor when
//! the source changes, and a thread with the PipeWire stream they go to.
//! Nothing runs on a timer.

use crate::frontend::lock;
use nexus_portal::{
    Target,
    capture::{Client, Event, Result},
};
use pipewire::{self as pw, spa};
use spa::{
    param::{
        ParamType,
        format::{FormatProperties, MediaSubtype, MediaType},
        video::VideoFormat,
    },
    pod::{ChoiceValue, Object, Pod, Property, PropertyFlags, Value, object, property},
    utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Rectangle, SpaTypes},
};
use std::collections::HashMap;
use std::os::fd::AsRawFd as _;
use std::ptr::NonNull;
use std::{
    cell::RefCell,
    io::Write,
    os::fd::{AsFd, OwnedFd},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

struct Picture {
    width: i32,
    height: i32,
    data: Vec<u8>,
}

enum Message {
    /// Send the newest picture once more.
    Again,
    Picture(Picture),
    Quit,
}

/// Where the stream is and how big.
#[derive(Debug, Clone, Copy)]
pub struct StreamInfo {
    pub node: u32,
    pub width: i32,
    pub height: i32,
    pub x: i32,
    pub y: i32,
}

/// Dropping it ends the share.
pub struct Cast {
    wake: OwnedFd,
    stream: pw::channel::Sender<Message>,
    ended: Arc<AtomicBool>,
}

impl Cast {
    /// Whether the source went away on its own.
    pub fn ended(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }
}

impl Drop for Cast {
    fn drop(&mut self) {
        let mut wake: std::fs::File = match self.wake.try_clone() {
            Ok(fd) => fd.into(),
            Err(_) => return,
        };
        let _ = wake.write_all(&[1]);
        let _ = self.stream.send(Message::Quit);
    }
}

/// Start sharing `target`. `gone` is called if it ends by itself: the window
/// closed, the screen was unplugged or PipeWire went away.
pub fn start(
    target: Target,
    cursors: bool,
    gone: impl FnOnce() + Send + 'static,
) -> Result<(Cast, StreamInfo)> {
    let (cancel, wake) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC)?;
    let (stream, messages) = pw::channel::channel::<Message>();
    let (ready, started) = mpsc::channel::<Result<StreamInfo>>();
    // Two pictures go round: one being filled, one waiting for the stream.
    let (back, spare) = mpsc::channel::<Vec<u8>>();
    let _ = back.send(Vec::new());
    let _ = back.send(Vec::new());
    let ended = Arc::new(AtomicBool::new(false));
    let gone: Gone = Arc::new(Mutex::new(Some(Box::new(gone))));

    let pictures = stream.clone();
    let again = stream.clone();
    let (flag, on_gone) = (ended.clone(), gone.clone());
    std::thread::Builder::new()
        .name("cast-capture".into())
        .spawn(move || {
            let mut messages = Some(messages);
            let result = capture_loop(&target, cursors, &cancel, &spare, &mut |first, picture| {
                if let (Some(mut info), Some(messages)) = (first, messages.take()) {
                    // The stream is made once the first picture gives its size.
                    let (node, waiting) = mpsc::channel();
                    let back = back.clone();
                    let again = again.clone();
                    let (flag, on_gone) = (flag.clone(), on_gone.clone());
                    let size = (picture.width, picture.height);
                    std::thread::Builder::new()
                        .name("cast-stream".into())
                        .spawn(move || {
                            if let Err(err) = stream_loop(size, messages, again, back, node) {
                                eprintln!("stream: {err}");
                                end(&flag, &on_gone);
                            }
                        })?;
                    info.node = waiting.recv_timeout(Duration::from_secs(5))?;
                    pictures
                        .send(Message::Picture(picture))
                        .map_err(|_| "the stream is gone")?;
                    let _ = ready.send(Ok(info));
                    return Ok(());
                }
                pictures
                    .send(Message::Picture(picture))
                    .map_err(|_| "the stream is gone".into())
            });
            match result {
                Ok(Ended::Cancelled) => {}
                Ok(Ended::SourceGone) => {
                    let _ = ready.send(Err("nothing to share".into()));
                    let _ = pictures.send(Message::Quit);
                    end(&flag, &on_gone);
                }
                Err(err) => {
                    let _ = ready.send(Err(err));
                    let _ = pictures.send(Message::Quit);
                    end(&flag, &on_gone);
                }
            }
        })?;

    let cast = Cast {
        wake,
        stream,
        ended,
    };
    let info = started.recv_timeout(Duration::from_secs(10))??;
    Ok((cast, info))
}

type Gone = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

fn end(flag: &AtomicBool, gone: &Gone) {
    flag.store(true, Ordering::SeqCst);
    let call = lock(gone).take();
    if let Some(call) = call {
        call();
    }
}

enum Ended {
    Cancelled,
    SourceGone,
}

fn capture_loop(
    target: &Target,
    cursors: bool,
    cancel: &OwnedFd,
    spare: &mpsc::Receiver<Vec<u8>>,
    send: &mut dyn FnMut(Option<StreamInfo>, Picture) -> Result<()>,
) -> Result<Ended> {
    let mut client = Client::connect()?;
    let stream = client.open(target, cursors)?;
    let position = match target {
        Target::Screen { name } => client
            .screens()
            .iter()
            .find(|s| s.name == *name)
            .map(|s| (s.x, s.y)),
        Target::Window { .. } => None,
    };
    let mut first = true;
    client.request(stream);
    loop {
        let events = client.wait(Some(cancel.as_fd()))?;
        for event in events {
            match event {
                Event::Cancelled => return Ok(Ended::Cancelled),
                Event::Stopped(_) => return Ok(Ended::SourceGone),
                Event::Windows => {}
                Event::Ready(_) => {
                    // Waits while the stream still has both pictures.
                    let Ok(mut data) = spare.recv() else {
                        return Ok(Ended::Cancelled);
                    };
                    let (width, height, pixels) = client.picture(stream).ok_or("no picture")?;
                    data.clear();
                    data.extend_from_slice(pixels);
                    let info = std::mem::take(&mut first).then(|| {
                        let (x, y) = position.unwrap_or_default();
                        StreamInfo {
                            node: 0,
                            width,
                            height,
                            x,
                            y,
                        }
                    });
                    send(
                        info,
                        Picture {
                            width,
                            height,
                            data,
                        },
                    )?;
                    client.request(stream);
                }
            }
        }
    }
}

#[derive(Default)]
struct Feed {
    /// The newest picture. It is kept, so that it can be sent again when the
    /// reader starts over: a still screen brings no new one.
    latest: Option<Picture>,
    /// The reader has not had it yet.
    unsent: bool,
    /// The size offered, and the size agreed on.
    offered: (i32, i32),
    agreed: Option<(i32, i32)>,
    streaming: bool,
}

fn serialize(value: &Value) -> Result<Vec<u8>> {
    Ok(
        spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), value)
            .map_err(|_| "cannot describe the stream")?
            .0
            .into_inner(),
    )
}

fn format_param((w, h): (i32, i32)) -> Result<Vec<u8>> {
    let size = Rectangle {
        width: w as u32,
        height: h as u32,
    };
    let rate = |num| Fraction { num, denom: 1 };
    let object = object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(FormatProperties::VideoFormat, Id, VideoFormat::BGRx),
        property!(FormatProperties::VideoSize, Rectangle, size),
        // Frames come when the picture changes, at most 60 a second.
        property!(FormatProperties::VideoFramerate, Fraction, rate(0)),
        property!(
            FormatProperties::VideoMaxFramerate,
            Choice,
            Range,
            Fraction,
            rate(60),
            rate(1),
            rate(60)
        ),
    );
    serialize(&Value::Object(object))
}

fn buffers_param((w, h): (i32, i32)) -> Result<Vec<u8>> {
    let int = |key, v| Property {
        key,
        flags: PropertyFlags::empty(),
        value: Value::Int(v),
    };
    let data_types = 1 << spa::sys::SPA_DATA_MemFd;
    let object = Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![
            Property {
                key: spa::sys::SPA_PARAM_BUFFERS_buffers,
                flags: PropertyFlags::empty(),
                value: Value::Choice(ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: 3,
                        min: 2,
                        max: 8,
                    },
                ))),
            },
            int(spa::sys::SPA_PARAM_BUFFERS_blocks, 1),
            int(spa::sys::SPA_PARAM_BUFFERS_size, w * h * 4),
            int(spa::sys::SPA_PARAM_BUFFERS_stride, w * 4),
            Property {
                key: spa::sys::SPA_PARAM_BUFFERS_dataType,
                flags: PropertyFlags::empty(),
                value: Value::Choice(ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Flags {
                        default: data_types,
                        flags: vec![data_types],
                    },
                ))),
            },
        ],
    };
    serialize(&Value::Object(object))
}

/// Put the newest picture into a free buffer, if there is one.
fn push(stream: &pw::stream::Stream, feed: &mut Feed) {
    let Some(picture) = &feed.latest else { return };
    if !feed.unsent || !feed.streaming || feed.agreed != Some((picture.width, picture.height)) {
        return;
    }
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return;
    };
    let Some(data) = buffer.datas_mut().first_mut() else {
        return;
    };
    let len = picture.data.len();
    let fits = data.data().is_some_and(|to| {
        let fits = to.len() >= len;
        if fits {
            to[..len].copy_from_slice(&picture.data);
        }
        fits
    });
    let chunk = data.chunk_mut();
    *chunk.offset_mut() = 0;
    *chunk.stride_mut() = picture.width * 4;
    *chunk.size_mut() = if fits { len as u32 } else { 0 };
    drop(buffer);
    feed.unsent = false;
    let _ = stream.trigger_process();
}

/// As [`push`], running one cycle if no buffer is free yet: the next one is
/// offered to `process`.
fn offer(stream: &pw::stream::Stream, feed: &mut Feed) {
    push(stream, feed);
    if feed.unsent && feed.streaming {
        let _ = stream.trigger_process();
    }
}

/// One buffer's memory, shared with whoever reads the stream.
struct Shared {
    fd: OwnedFd,
    at: NonNull<std::ffi::c_void>,
    len: usize,
}

impl Shared {
    fn new(len: usize) -> Result<Self> {
        use rustix::fs::{MemfdFlags, SealFlags};
        let fd = rustix::fs::memfd_create(
            "nexus-screencast",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )?;
        rustix::fs::ftruncate(&fd, len as u64)?;
        // The reader maps it too and must not be able to pull it from under us.
        rustix::fs::fcntl_add_seals(&fd, SealFlags::SHRINK | SealFlags::GROW | SealFlags::SEAL)?;
        // SAFETY: a new mapping wherever the kernel likes, of a file that is
        // ours and sealed at this length.
        let at = unsafe {
            rustix::mm::mmap(
                std::ptr::null_mut(),
                len,
                rustix::mm::ProtFlags::READ | rustix::mm::ProtFlags::WRITE,
                rustix::mm::MapFlags::SHARED,
                &fd,
                0,
            )?
        };
        let at = NonNull::new(at).ok_or("no memory")?;
        Ok(Self { fd, at, len })
    }

    /// # Safety
    /// `buffer` is a buffer offered by `add_buffer` with at least one block.
    unsafe fn give_to(&self, buffer: *mut pw::sys::pw_buffer) {
        // SAFETY: as promised by the caller.
        unsafe {
            let data = &mut *(*(*buffer).buffer).datas;
            data.type_ = spa::sys::SPA_DATA_MemFd;
            data.flags = spa::sys::SPA_DATA_FLAG_READWRITE;
            data.fd = self.fd.as_raw_fd() as i64;
            data.mapoffset = 0;
            data.maxsize = self.len as u32;
            data.data = self.at.as_ptr();
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: the mapping made in `new`, unmapped once.
        let _ = unsafe { rustix::mm::munmap(self.at.as_ptr(), self.len) };
    }
}

fn stream_loop(
    size: (i32, i32),
    messages: pw::channel::Receiver<Message>,
    again: pw::channel::Sender<Message>,
    back: mpsc::Sender<Vec<u8>>,
    node: mpsc::Sender<u32>,
) -> Result<()> {
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;
    let stream = pw::stream::StreamRc::new(
        core.clone(),
        "nexus-screencast",
        pw::properties::properties! {
            *pw::keys::NODE_NAME => "nexus-screencast",
            *pw::keys::MEDIA_CLASS => "Video/Source",
        },
    )?;
    let feed = Rc::new(RefCell::new(Feed {
        offered: size,
        ..Feed::default()
    }));

    let lost = Rc::new(std::cell::Cell::new(false));
    let _core_listener = core
        .add_listener_local()
        .error({
            let (mainloop, lost) = (mainloop.clone(), lost.clone());
            move |id, _, _, message| {
                if id == 0 {
                    eprintln!("pipewire: {message}");
                    lost.set(true);
                    mainloop.quit();
                }
            }
        })
        .register();

    let memory = Rc::new(RefCell::new(HashMap::<usize, Shared>::new()));
    let _listener = stream
        .add_local_listener_with_user_data(feed.clone())
        .state_changed(move |stream, feed, _, new| {
            use pw::stream::StreamState;
            if matches!(new, StreamState::Paused | StreamState::Streaming) {
                let _ = node.send(stream.node_id());
            }
            let mut feed = feed.borrow_mut();
            feed.streaming = new == StreamState::Streaming;
            feed.unsent |= feed.streaming;
            offer(stream, &mut feed);
            if feed.streaming {
                // The reader may not be in the graph for the first cycle, and
                // a still screen brings no second picture: send it again.
                let again = again.clone();
                std::thread::spawn(move || {
                    for wait in [100, 400] {
                        std::thread::sleep(Duration::from_millis(wait));
                        let _ = again.send(Message::Again);
                    }
                });
            }
        })
        .param_changed(|stream, feed, id, param| {
            if id != ParamType::Format.as_raw() {
                return;
            }
            let mut feed = feed.borrow_mut();
            let mut info = spa::param::video::VideoInfoRaw::default();
            if param.is_none_or(|p| info.parse(p).is_err()) {
                feed.agreed = None;
                return;
            }
            let size = (info.size().width as i32, info.size().height as i32);
            feed.agreed = Some(size);
            if let Ok(bytes) = buffers_param(size)
                && let Some(pod) = Pod::from_bytes(&bytes)
                && let Err(err) = stream.update_params(&mut [pod])
            {
                eprintln!("stream buffers: {err}");
            }
            feed.unsent = true;
            offer(stream, &mut feed);
        })
        // The buffers are our own memory files: browsers read nothing else.
        .add_buffer({
            let memory = memory.clone();
            move |_, feed, buffer| {
                let Some((w, h)) = feed.borrow().agreed else {
                    return;
                };
                match Shared::new(w as usize * h as usize * 4) {
                    Ok(shared) => {
                        // SAFETY: PipeWire hands over a new buffer with the one
                        // block asked for, ours to fill in until it is removed.
                        unsafe { shared.give_to(buffer) };
                        memory.borrow_mut().insert(buffer as usize, shared);
                    }
                    Err(err) => eprintln!("stream memory: {err}"),
                }
            }
        })
        .remove_buffer({
            let memory = memory.clone();
            move |_, _, buffer| {
                memory.borrow_mut().remove(&(buffer as usize));
            }
        })
        .process(|stream, feed| {
            // A buffer came back; a picture may still be waiting for it.
            if let Ok(mut feed) = feed.try_borrow_mut() {
                push(stream, &mut feed);
            }
        })
        .register()?;

    let _messages = messages.attach(mainloop.loop_(), {
        let (mainloop, stream, feed) = (mainloop.clone(), stream.clone(), feed.clone());
        move |message| match message {
            Message::Quit => mainloop.quit(),
            Message::Again => {
                let mut feed = feed.borrow_mut();
                feed.unsent = true;
                offer(&stream, &mut feed);
            }
            Message::Picture(picture) => {
                let mut feed = feed.borrow_mut();
                let size = (picture.width, picture.height);
                if let Some(old) = feed.latest.replace(picture) {
                    let _ = back.send(old.data);
                }
                feed.unsent = true;
                if size != feed.offered {
                    feed.offered = size;
                    feed.agreed = None;
                    if let Ok(bytes) = format_param(size)
                        && let Some(pod) = Pod::from_bytes(&bytes)
                        && let Err(err) = stream.update_params(&mut [pod])
                    {
                        eprintln!("stream size: {err}");
                    }
                }
                offer(&stream, &mut feed);
            }
        }
    });

    let format = format_param(size)?;
    let pod = Pod::from_bytes(&format).ok_or("bad format")?;
    stream.connect(
        spa::utils::Direction::Output,
        None,
        pw::stream::StreamFlags::DRIVER | pw::stream::StreamFlags::ALLOC_BUFFERS,
        &mut [pod],
    )?;
    mainloop.run();
    if lost.get() {
        return Err("PipeWire went away".into());
    }
    Ok(())
}
