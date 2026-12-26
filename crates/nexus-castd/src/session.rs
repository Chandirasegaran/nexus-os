//! One cast, on its own thread, from connecting to the end.

use crate::{direct, screen, testing};
use nexus_castd::{
    Result, cast2,
    discover::{Device, Kind},
    http::{self, Server, Source},
    media::{self, Out, Picture, Sound},
    net::{self, Hole},
    text, upnp, wfd,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use serde_json::json;
use std::{
    io::{Read, Write},
    net::{IpAddr, SocketAddr, TcpListener},
    os::{fd::AsFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    time::{Duration, Instant},
};

pub enum What {
    Screen,
    Sound,
    File(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Order {
    Stop,
    PlayPause,
    /// The pictures stopped by themselves.
    Failed,
}

/// The way to tell a running session something.
pub struct Handle {
    orders: mpsc::Sender<Order>,
    wake: UnixStream,
}

impl Handle {
    pub fn tell(&self, order: Order) {
        let _ = self.orders.send(order);
        let _ = (&self.wake).write_all(&[1]);
    }
}

pub struct Orders {
    orders: mpsc::Receiver<Order>,
    wake: UnixStream,
    /// For the session's own helpers to speak to it.
    own: mpsc::Sender<Order>,
    poke: UnixStream,
}

impl Orders {
    fn failed(&self) -> impl FnOnce(String) + Send + 'static {
        let (own, poke) = (self.own.clone(), self.poke.try_clone());
        move |why| {
            eprintln!("nexus-castd: {why}");
            let _ = own.send(Order::Failed);
            if let Ok(mut poke) = poke {
                let _ = poke.write_all(&[1]);
            }
        }
    }

    /// Wait for an order, for something on `socket`, or for `most`.
    fn wait(&mut self, socket: Option<&dyn AsFd>, most: Duration) -> (Option<Order>, bool) {
        if let Ok(order) = self.orders.try_recv() {
            return (Some(order), false);
        }
        let mut fds = vec![PollFd::new(&self.wake, PollFlags::IN)];
        let fd = socket.map(|s| s.as_fd());
        if let Some(fd) = &fd {
            fds.push(PollFd::new(fd, PollFlags::IN));
        }
        let time = Timespec {
            tv_sec: most.as_secs() as i64,
            tv_nsec: most.subsec_nanos().into(),
        };
        let _ = poll(&mut fds, Some(&time));
        let woken = !fds[0].revents().is_empty();
        let ready = fds.get(1).is_some_and(|f| !f.revents().is_empty());
        if woken {
            let _ = self.wake.read(&mut [0; 16]);
        }
        (self.orders.try_recv().ok(), ready)
    }

    /// Whether Stop was asked while we were busy connecting.
    fn stopped(&mut self) -> bool {
        matches!(self.orders.try_recv(), Ok(Order::Stop))
    }
}

pub fn channel() -> Result<(Handle, Orders)> {
    let (tx, rx) = mpsc::channel();
    let (read, write) = UnixStream::pair().map_err(text)?;
    read.set_nonblocking(true).map_err(text)?;
    let poke = write.try_clone().map_err(text)?;
    Ok((
        Handle {
            orders: tx.clone(),
            wake: write,
        },
        Orders {
            orders: rx,
            wake: read,
            own: tx,
            poke,
        },
    ))
}

/// Run one cast to its end. `casting` is called once it is under way.
pub fn run(device: &Device, what: What, mut orders: Orders, casting: &dyn Fn(&str)) -> Result<()> {
    match (device.kind, what) {
        (Kind::Chromecast | Kind::CastSpeaker, what) => {
            chromecast(device, what, &mut orders, casting)
        }
        (Kind::Dlna, What::File(path)) => dlna(device, &path, &mut orders, casting),
        (Kind::AirPlay, What::Sound) => airplay(device, &mut orders, casting),
        (Kind::Miracast, What::Screen) => miracast(device, &mut orders, casting),
        _ => Err("This device cannot show that.".into()),
    }
}

fn title(path: &Path) -> String {
    path.file_stem()
        .map(|n| upnp::shown(&n.to_string_lossy()))
        .unwrap_or_default()
}

fn serve_file(device: &Device, path: &Path) -> Result<(Server, Hole, String, &'static str)> {
    let ending = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let name = format!("media.{ending}");
    let mime = http::content_type(&name);
    if mime == "application/octet-stream"
        || (device.kind != Kind::Dlna && matches!(ending.as_str(), "avi" | "mov" | "ts"))
    {
        return Err("This device cannot play this kind of file.".into());
    }
    if !path.is_file() {
        return Err("That is not a file.".into());
    }
    let peer = device.address.ip();
    let source = Source::File {
        path: path.into(),
        name: name.clone(),
    };
    let server = Server::start(net::local_for(peer)?, peer, source)?;
    let hole = Hole::open(&peer.to_string(), "tcp", server.port())?;
    let url = server.url(&name);
    Ok((server, hole, url, mime))
}

/// A folder of our own in memory, gone with the cast.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let base = std::env::var_os("XDG_RUNTIME_DIR").ok_or("no runtime folder")?;
        let path = PathBuf::from(base).join(format!("nexus-cast-{}", net::token()?));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(text)?;
        Ok(Self(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The picture and sound source for `what`. The share must outlive them.
fn sources(what: &What) -> Result<(Option<screen::Share>, Picture, Sound)> {
    let screen = matches!(what, What::Screen);
    // "portal": a test with a compositor and a portal of its own.
    if testing() && std::env::var("NEXUS_CAST_TEST").as_deref() != Ok("portal") {
        let picture = if screen { Picture::Test } else { Picture::None };
        return Ok((None, picture, Sound::Test));
    }
    if !screen {
        return Ok((None, Picture::None, Sound::Monitor));
    }
    let share = screen::choose()?;
    let picture = Picture::PipeWire {
        fd: share.fd(),
        node: share.node,
    };
    Ok((Some(share), picture, Sound::Monitor))
}

/// Ask until the device answers with what `take` looks for.
fn until<T>(
    link: &mut cast2::Connection,
    orders: &mut Orders,
    mut take: impl FnMut(&cast2::Message) -> Option<Result<T>>,
) -> Result<T> {
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if orders.stopped() {
            return Err(String::new());
        }
        let Some(message) = link.receive()? else {
            continue;
        };
        pong(link, &message)?;
        if let Some(found) = take(&message) {
            return found;
        }
    }
    Err("The device did not answer.".into())
}

fn pong(link: &mut cast2::Connection, message: &cast2::Message) -> Result<()> {
    if message.namespace == cast2::HEARTBEAT && message.json()["type"] == "PING" {
        link.send(&cast2::Message::new(
            &message.destination,
            &message.source,
            cast2::HEARTBEAT,
            &json!({"type": "PONG"}),
        ))?;
    }
    Ok(())
}

/// How long a television may take to show the picture.
const PATIENCE: Duration = Duration::from_secs(20);
/// The same for the first way to send it, while there is another.
const FIRST: Duration = Duration::from_secs(12);
const PIECES: &str = "application/vnd.apple.mpegurl";

/// How many pieces the playlist holds.
fn pieces(list: &Path) -> usize {
    std::fs::read_to_string(list).map_or(0, |l| l.matches("#EXTINF").count())
}

/// A moment for the picture to start, until `end`.
fn pause(orders: &mut Orders, end: Instant) -> Result<()> {
    match orders.wait(None, Duration::from_millis(100)).0 {
        // Stopped: there is nothing to say.
        Some(Order::Stop) => Err(String::new()),
        Some(Order::Failed) => Err("The picture did not start.".into()),
        _ if Instant::now() > end => Err("The picture did not start.".into()),
        _ => Ok(()),
    }
}

/// Whether the player's `state` shows what was sent. `since` keeps when the wait
/// for that began, and is `None` while there is nothing to wait for.
fn shows(
    state: &str,
    live: bool,
    still: bool,
    playing: bool,
    since: &mut Option<Instant>,
) -> bool {
    let shows = state == "PLAYING"
        || (state == "PAUSED" && !live)
        || (still && state != "BUFFERING");
    if shows {
        *since = None;
    } else if state == "BUFFERING" {
        since.get_or_insert_with(Instant::now);
    } else if state == "PAUSED" && playing {
        // Paused with the television's remote: the picture was there.
        *since = None;
    }
    shows
}
const ME: &str = "sender-0";
const DEVICE: &str = "receiver-0";

/// Our player among the applications a receiver says it runs.
fn player(status: &serde_json::Value) -> Option<(String, String)> {
    let apps = status["status"]["applications"].as_array()?;
    let app = apps.iter().find(|a| a["appId"] == cast2::PLAYER)?;
    Some((
        app["transportId"].as_str()?.into(),
        app["sessionId"].as_str()?.into(),
    ))
}

fn chromecast(
    device: &Device,
    what: What,
    orders: &mut Orders,
    casting: &dyn Fn(&str),
) -> Result<()> {
    // What is to be shown is ready before the device is told anything.
    let peer = device.address.ip();
    let mut kept: (
        Option<screen::Share>,
        Option<Folder>,
        Option<media::Running>,
    ) = (None, None, None);
    let (web, _hole, ways, live, name, note);
    match &what {
        What::File(path) => {
            let (server, hole, at, kind) = serve_file(device, path)?;
            (web, _hole, ways) = (server, hole, vec![(at, kind)]);
            (live, name, note) = (false, title(path), "");
        }
        What::Screen | What::Sound => {
            if matches!(what, What::Screen) && device.kind == Kind::CastSpeaker {
                return Err("A speaker has no picture.".into());
            }
            let (share, picture, sound) = sources(&what)?;
            kept.0 = share;
            let folder = Folder::new()?;
            let height = match what {
                What::Screen => media::encoder()?.1,
                _ => 1080,
            };
            let running = media::Running::start(
                &picture,
                sound,
                1080,
                &Out::Live(&folder.0),
                orders.failed(),
            )?;
            let end = Instant::now() + Duration::from_secs(20);
            let feed = running.feed().ok_or("no feed")?;
            let mut head = running.head();
            while !feed.ready() || (matches!(what, What::Screen) && head.is_none()) {
                pause(orders, end)?;
                head = running.head();
            }
            let source = Source::Live {
                folder: folder.0.clone(),
                head: head.unwrap_or_default(),
                feed,
            };
            let server = Server::start(net::local_for(peer)?, peer, source)?;
            let hole = Hole::open(&peer.to_string(), "tcp", server.port())?;
            // One endless file first, as VLC sends it, which every player of
            // Google's takes and which is seconds nearer; else small pieces.
            ways = match what {
                What::Screen => vec![
                    (server.url(http::STREAM), "video/x-matroska"),
                    (server.url(http::HEAD), PIECES),
                ],
                _ => vec![
                    (server.url(http::SOUND), "audio/aac"),
                    (server.url("live.m3u8"), PIECES),
                ],
            };
            (web, _hole) = (server, hole);
            (live, name) = (true, "NexusOS".to_string());
            note = if matches!(what, What::Screen) && height < 1080 {
                "720p: no video encoder chip"
            } else {
                ""
            };
            kept.1 = Some(folder);
            kept.2 = Some(running);
        }
    }

    let mut link = cast2::Connection::open(device.address)?;
    let say = |link: &mut cast2::Connection, to: &str, namespace, payload| {
        link.send(&cast2::Message::new(ME, to, namespace, &payload))
    };
    say(
        &mut link,
        DEVICE,
        cast2::CONNECTION,
        json!({"type": "CONNECT"}),
    )?;
    say(
        &mut link,
        DEVICE,
        cast2::RECEIVER,
        json!({"type": "LAUNCH", "appId": cast2::PLAYER, "requestId": 1}),
    )?;
    let (transport, session) = until(&mut link, orders, |m| {
        let status = m.json();
        if status["type"] == "LAUNCH_ERROR" {
            return Some(Err("The device could not start its player.".into()));
        }
        player(&status).map(Ok)
    })?;
    let stop = json!({"type": "STOP", "sessionId": session, "requestId": 9});
    say(
        &mut link,
        &transport,
        cast2::CONNECTION,
        json!({"type": "CONNECT"}),
    )?;
    let mut ways = ways.into_iter().peekable();
    let (url, mime) = ways.next().ok_or("nothing to show")?;
    // The number of the LOAD that counts, and the player's number for one that
    // is given up: what is still said about that is old.
    let mut loading = 2;
    let mut old = None;
    say(
        &mut link,
        &transport,
        cast2::MEDIA,
        cast2::load(loading, &url, mime, live, &name),
    )?;
    // Only the player's own word makes this "casting"; a photo never "plays".
    let still = mime.starts_with("image/");
    let mut media_session = None;
    let mut playing = false;
    let mut waiting_since = Some(Instant::now());
    let mut last = String::new();
    let mut paused = false;
    let mut request = 10;
    let mut ping = Instant::now() + Duration::from_secs(5);
    let mut heard = Instant::now();
    let failed = loop {
        // With another way left there is no need to wait that long.
        let most = if ways.peek().is_some() && !playing {
            FIRST
        } else {
            PATIENCE
        };
        let patience = waiting_since.map(|since| since + most);
        let (order, mut ready) = if link.buffered() {
            (None, true)
        } else {
            let until = patience.map_or(ping, |p| p.min(ping));
            let most = until.saturating_duration_since(Instant::now());
            orders.wait(Some(link.socket()), most)
        };
        match order {
            Some(Order::Stop) => return say(&mut link, DEVICE, cast2::RECEIVER, stop),
            Some(Order::Failed) => break "The picture stopped.",
            Some(Order::PlayPause) if !live && media_session.is_some() => {
                paused = !paused;
                request += 1;
                let kind = if paused { "PAUSE" } else { "PLAY" };
                say(
                    &mut link,
                    &transport,
                    cast2::MEDIA,
                    json!({"type": kind, "mediaSessionId": media_session, "requestId": request}),
                )?;
            }
            _ => {}
        }
        if Instant::now() >= ping {
            say(&mut link, DEVICE, cast2::HEARTBEAT, json!({"type": "PING"}))?;
            // Asked too, in case a change was not told.
            request += 1;
            let ask = json!({"type": "GET_STATUS", "requestId": request});
            say(&mut link, &transport, cast2::MEDIA, ask)?;
            ping = Instant::now() + Duration::from_secs(5);
            if heard.elapsed() > Duration::from_secs(30) {
                return Err("The device stopped answering.".into());
            }
        }
        let mut ended = None;
        while ready && ended.is_none() {
            if let Some(message) = link.receive()? {
                heard = Instant::now();
                pong(&mut link, &message)?;
                let status = message.json();
                if let Some(said) = cast2::said(&status)
                    && said != last
                {
                    eprintln!("nexus-castd: the player: {said}");
                    last = said;
                }
                let now = &status["status"][0];
                let number = now["mediaSessionId"].as_i64();
                if number.is_some() && number == old {
                    ready = link.buffered();
                    continue;
                }
                // Somebody else took the device, or the file came to its end.
                if status["type"] == "RECEIVER_STATUS" && player(&status).is_none()
                    || status["type"] == "CLOSE"
                    || (now["idleReason"] == "FINISHED" && (playing || !live))
                {
                    return Ok(());
                }
                let about = status["requestId"].as_u64().unwrap_or(0);
                if matches!(now["idleReason"].as_str(), Some("ERROR" | "FINISHED"))
                    || matches!(
                        status["type"].as_str(),
                        Some("LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST")
                            if !playing && (about == 0 || about == u64::from(loading))
                    )
                {
                    ended = Some("The device could not play this.");
                }
                media_session = number.or(media_session);
                if let Some(state) = now["playerState"].as_str() {
                    paused = state == "PAUSED";
                    if shows(state, live, still, playing, &mut waiting_since) && !playing {
                        playing = true;
                        casting(note);
                    }
                }
            }
            ready = link.buffered();
        }
        let late = waiting_since.is_some_and(|since| since.elapsed() >= most);
        if ended.is_none() && !late {
            continue;
        }
        if !playing && let Some((url, mime)) = ways.next() {
            eprintln!("nexus-castd: it does not take the stream, trying {mime}");
            // A player starts three pieces behind the newest one (RFC 8216,
            // 6.3.3), so it is told of them only when there are three.
            let end = Instant::now() + Duration::from_secs(20);
            let list = kept.1.as_ref().map(|f| f.0.join("live.m3u8"));
            while list.as_ref().is_some_and(|l| pieces(l) < 3) {
                pause(orders, end)?;
            }
            request += 1;
            (loading, old, media_session) = (request, media_session, None);
            say(
                &mut link,
                &transport,
                cast2::MEDIA,
                cast2::load(loading, &url, mime, live, &name),
            )?;
            waiting_since = Some(Instant::now());
            continue;
        }
        break if !web.asked() {
            "The device could not reach this computer. Are both on the same network?"
        } else if let Some(why) = ended {
            why
        } else if live {
            "The device showed no picture."
        } else {
            "The device did not start playing."
        };
    };
    let _ = say(&mut link, DEVICE, cast2::RECEIVER, stop);
    Err(failed.into())
}

fn dlna(device: &Device, path: &Path, orders: &mut Orders, casting: &dyn Fn(&str)) -> Result<()> {
    let renderer = device.renderer.as_ref().ok_or("no television")?;
    let (_server, _hole, url, mime) = serve_file(device, path)?;
    upnp::load(renderer, &title(path), &url, mime)?;
    casting("");
    let mut paused = false;
    let mut played = false;
    let mut silent = 0;
    loop {
        match orders.wait(None, Duration::from_secs(5)).0 {
            Some(Order::Stop | Order::Failed) => return upnp::stop(renderer),
            Some(Order::PlayPause) => {
                paused = !paused;
                if paused {
                    upnp::pause(renderer)?;
                } else {
                    upnp::play(renderer)?;
                }
            }
            None => match upnp::state(renderer) {
                Ok(state) => {
                    silent = 0;
                    match state.as_str() {
                        "PLAYING" => (played, paused) = (true, false),
                        "PAUSED_PLAYBACK" => (played, paused) = (true, true),
                        "STOPPED" | "NO_MEDIA_PRESENT" if played => return Ok(()),
                        _ => {}
                    }
                }
                Err(e) => {
                    silent += 1;
                    if silent >= 6 {
                        return Err(format!("The television stopped answering: {e}"));
                    }
                }
            },
        }
    }
}

fn pactl(arguments: &[&str]) -> Result<String> {
    let out = Command::new("pactl")
        .args(arguments)
        .output()
        .map_err(|e| format!("pactl: {e}"))?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .ok_or_else(|| "The sound system refused.".into())
}

/// PipeWire's own AirPlay support, switched on for the length of the cast.
fn airplay(device: &Device, orders: &mut Orders, casting: &dyn Fn(&str)) -> Result<()> {
    let peer = device.address.ip();
    let before = pactl(&["get-default-sink"])?;
    // The speaker asks for the time and for lost packets on these ports.
    let holes: Vec<Hole> = (6001..=6004)
        .map(|p| Hole::open(&peer.to_string(), "udp", p))
        .collect::<Result<_>>()?;
    let module = pactl(&["load-module", "module-raop-discover"])?;
    let result = (|| {
        let wanted = peer.to_string();
        let end = Instant::now() + Duration::from_secs(15);
        let sink = loop {
            let sinks = pactl(&["list", "short", "sinks"])?;
            let found = sinks
                .lines()
                .filter_map(|l| l.split('\t').nth(1))
                .find(|name| name.starts_with("raop_sink.") && name.contains(&wanted));
            if let Some(name) = found {
                break name.to_string();
            }
            if Instant::now() > end || orders.stopped() {
                return Err("The speaker did not appear.".into());
            }
            std::thread::sleep(Duration::from_millis(500));
        };
        pactl(&["set-default-sink", &sink])?;
        casting("");
        while !matches!(
            orders.wait(None, Duration::from_secs(3600)).0,
            Some(Order::Stop)
        ) {}
        Ok(())
    })();
    let _ = pactl(&["set-default-sink", &before]);
    let _ = pactl(&["unload-module", &module]);
    drop(holes);
    result
}

fn miracast(device: &Device, orders: &mut Orders, casting: &dyn Fn(&str)) -> Result<()> {
    let (share, picture, sound) = sources(&What::Screen)?;
    let (link, local, peer): (Option<direct::Link>, IpAddr, Option<IpAddr>) = match &device.direct {
        Some((path, address)) => {
            let link = direct::connect(path, address)?;
            let local = link.local;
            (Some(link), local, None)
        }
        // Only the tests: a screen on the network we are on.
        None => {
            let peer = device.address.ip();
            (None, net::local_for(peer)?, Some(peer))
        }
    };
    let listener = TcpListener::bind(SocketAddr::new(local, wfd::PORT)).map_err(text)?;
    listener.set_nonblocking(true).map_err(text)?;
    // Over Wi-Fi Direct the screen's address is known only when it calls.
    let from = peer.map_or("private".to_string(), |p| p.to_string());
    let _hole = Hole::open(&from, "tcp", wfd::PORT)?;
    let end = Instant::now() + Duration::from_secs(30);
    let (mut screen, address) = loop {
        match listener.accept() {
            Ok((s, a)) if peer.is_none_or(|p| p == a.ip()) && net::private(a.ip()) => break (s, a),
            Ok(_) => continue,
            Err(_) => {}
        }
        let most = end.saturating_duration_since(Instant::now());
        let (order, _) = orders.wait(Some(&listener), most);
        if matches!(order, Some(Order::Stop)) {
            return Ok(());
        }
        if most.is_zero() {
            return Err("The screen did not call.".into());
        }
    };
    drop(listener);
    screen.set_nonblocking(false).map_err(text)?;
    screen
        .set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(text)?;
    let session = u32::from_str_radix(&net::token()?[..7], 16).map_err(text)?;
    let height = media::encoder()?.1;
    let mut source = wfd::Source::new(&local.to_string(), &session.to_string(), height);
    let mut running = None;
    let mut inbox = Vec::new();
    let send = |screen: &mut std::net::TcpStream, step: &wfd::Step| match step {
        wfd::Step::Send(message) => screen.write_all(message.encode().as_bytes()).map_err(text),
        _ => Ok(()),
    };
    send(&mut screen, &source.start())?;
    let mut alive = Instant::now() + Duration::from_secs(30);
    let mut heard = Instant::now();
    loop {
        let most = alive.saturating_duration_since(Instant::now());
        let (order, ready) = orders.wait(Some(&screen), most);
        match order {
            Some(Order::Stop) => break,
            Some(Order::Failed) => return Err("The picture stopped.".into()),
            _ => {}
        }
        if Instant::now() >= alive {
            if heard.elapsed() > Duration::from_secs(if running.is_some() { 70 } else { 30 }) {
                return Err("The screen stopped answering.".into());
            }
            if running.is_some() {
                send(&mut screen, &source.keep_alive())?;
            }
            alive = Instant::now() + Duration::from_secs(30);
        }
        if !ready {
            continue;
        }
        let mut buffer = [0; 4096];
        let n = screen.read(&mut buffer).map_err(text)?;
        if n == 0 {
            return Ok(());
        }
        heard = Instant::now();
        inbox.extend_from_slice(&buffer[..n]);
        while let Some(message) = wfd::take(&mut inbox)? {
            for step in source.receive(&message)? {
                send(&mut screen, &step)?;
                match step {
                    wfd::Step::Play(stream) => {
                        running = Some(media::Running::start(
                            &picture,
                            if stream.sound { sound } else { Sound::None },
                            stream.video.height,
                            &Out::Rtp {
                                to: address.ip(),
                                port: stream.port,
                            },
                            orders.failed(),
                        )?);
                        casting("");
                    }
                    wfd::Step::End => return Ok(()),
                    wfd::Step::Send(_) => {}
                }
            }
        }
    }
    let goodbye = wfd::Message::new(
        "SET_PARAMETER rtsp://localhost/wfd1.0 RTSP/1.0",
        &[("CSeq", "100")],
        "wfd_trigger_method: TEARDOWN\r\n",
    );
    let _ = screen.write_all(goodbye.encode().as_bytes());
    drop((running, share, link));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn casting_means_playing_and_a_pause_ends_no_cast() {
        let mut since = Some(Instant::now());
        for state in ["IDLE", "BUFFERING", "PAUSED"] {
            assert!(!shows(state, true, false, false, &mut since), "{state}");
            assert!(since.is_some(), "{state}");
        }
        assert!(shows("PLAYING", true, false, false, &mut since) && since.is_none());
        // It buffers, then somebody pauses it with the television's remote.
        shows("BUFFERING", true, false, true, &mut since);
        assert!(since.is_some());
        shows("PAUSED", true, false, true, &mut since);
        assert!(since.is_none(), "a paused cast would end after 20 s");
    }
}
