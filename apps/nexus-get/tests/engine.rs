//! The engine against a server on this computer: with two "lines", which are
//! two addresses of the loopback, and with everything that can go wrong. Every
//! finished file is compared byte for byte.

mod server;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use nexus_get::{Download, Line, Lines, Options, Request, State, Status, Trouble};
use server::{A, B, Fault, Server};

const SIZE: usize = 2_000_000;

fn options() -> Options {
    Options {
        min_part: 64 * 1024,
        stall: Duration::from_millis(700),
        patience: Duration::from_millis(1500),
        give_up: Duration::from_secs(6),
        retry_first: Duration::from_millis(100),
        retry_most: Duration::from_millis(400),
        relook: Duration::from_millis(100),
        tell: Duration::from_millis(30),
        ..Options::default()
    }
}

fn two() -> Lines {
    Arc::new(|| {
        [("Cable", A), ("Home", B)]
            .map(|(title, address)| Line {
                title: title.into(),
                address,
            })
            .into()
    })
}

fn one() -> Lines {
    Arc::new(Vec::new)
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        // The tests run beside each other: each has a folder of its own.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("nexus-get-{name}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn names(&self) -> Vec<String> {
        let mut all: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        all.sort();
        all
    }

    fn request(&self, server: &Server, path: &str) -> Request {
        Request::new(server.url(path), self.0.clone())
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn start(request: Request, lines: Lines) -> Download {
    Download::start(request, options(), lines, |_| {})
}

/// Run to the end and check that the file is the server's.
fn whole(server: &Server, folder: &Folder, request: Request, lines: Lines) -> Status {
    let status = start(request, lines).wait();
    assert_eq!(status.state, State::Done, "{:?}", server.log());
    same(server, folder, &status);
    status
}

fn same(server: &Server, folder: &Folder, status: &Status) {
    let path = status.path.as_ref().unwrap();
    assert!(path.starts_with(&folder.0));
    let got = std::fs::read(path).unwrap();
    let data = server.site.lock().unwrap().data.clone();
    assert_eq!(got.len(), data.len());
    assert!(got == *data, "the file differs from the server's");
    assert!(!folder.names().iter().any(|n| n.ends_with(".part")));
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(20), "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn from(server: &Server, line: std::net::Ipv4Addr) -> usize {
    server
        .log()
        .iter()
        .filter(|a| a.from == std::net::IpAddr::from(line) && !a.is_probe())
        .count()
}

#[test]
fn parts_over_both_lines() {
    let (server, folder) = (Server::new(SIZE), Folder::new("both"));
    let status = whole(&server, &folder, folder.request(&server, "/big.iso"), two());
    assert_eq!(folder.names(), ["big.iso"]);
    assert_eq!(status.total, Some(SIZE as u64));
    assert!(
        from(&server, A) >= 2 && from(&server, B) >= 2,
        "{:?}",
        server.log()
    );
    for asked in server.log().iter().filter(|a| !a.is_probe()) {
        assert_eq!(asked.if_range.as_deref(), Some("\"one\""));
    }
}

#[test]
fn without_boost_one_plain_stream() {
    let (server, folder) = (Server::new(SIZE), Folder::new("one"));
    whole(&server, &folder, folder.request(&server, "/big.iso"), one());
    let log = server.log();
    assert_eq!(log.len(), 2, "{log:?}");
    assert_eq!(log[1].range, Some((0, SIZE as u64 - 1)));
}

#[test]
fn no_parts_downloads_normally() {
    let (server, folder) = (Server::new(SIZE), Folder::new("noranges"));
    server.set(|s| s.ranges = false);
    whole(&server, &folder, folder.request(&server, "/big.iso"), two());
    // The first answer is already the file, so a link that works once works.
    assert_eq!(server.log().len(), 1);
}

#[test]
fn a_server_that_lies_about_parts() {
    for (name, lie) in [
        ("shifted", Fault::Shifted),
        ("whole", Fault::Whole),
        ("416", Fault::Status(416)),
        ("encoded", Fault::Encoded),
    ] {
        let (server, folder) = (Server::new(SIZE), Folder::new(name));
        server.fault(move |a| match a.range {
            Some(r) if r != (0, 0) => lie.clone(),
            _ => Fault::None,
        });
        whole(&server, &folder, folder.request(&server, "/big.iso"), two());
        assert!(
            server.log().iter().any(|a| a.range.is_none()),
            "{name}: no plain request"
        );
    }
}

#[test]
fn a_file_that_changes_midway_is_not_mixed() {
    let (server, folder) = (Server::new(SIZE), Folder::new("changes"));
    server.set(|s| s.pace = Box::new(|_| Duration::from_millis(15)));
    let download = start(folder.request(&server, "/big.iso"), two());
    until("parts under way", || download.status().done > 200_000);
    server.set(|s| {
        s.data = Arc::new(server::bytes(SIZE + 1000, 99));
        s.etag = "\"two\"".into();
    });
    // What runs now still brings the old file; cut it, so the rest is asked anew.
    download.pause();
    until("paused", || download.status().state == State::Paused);
    download.resume();
    let status = download.wait();
    assert_eq!(status.state, State::Done);
    same(&server, &folder, &status);
}

#[test]
fn a_file_that_changes_midway_is_not_taken_for_the_one_asked_for() {
    let (server, folder) = (Server::new(SIZE), Folder::new("other"));
    server.set(|s| s.pace = Box::new(|_| Duration::from_millis(15)));
    let mut request = folder.request(&server, "/big.iso");
    request.expect_size = Some(SIZE as u64);
    let download = start(request, two());
    until("parts under way", || download.status().done > 200_000);
    // Signed out meanwhile: a small page in place of the file.
    server.set(|s| {
        s.data = Arc::new(server::bytes(3000, 99));
        s.etag = "\"page\"".into();
    });
    download.pause();
    until("paused", || download.status().state == State::Paused);
    download.resume();
    assert_eq!(download.wait().state, State::Failed(Trouble::OtherFile));
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 0);
}

#[test]
fn short_answers_are_asked_again_for_the_rest() {
    let (server, folder) = (Server::new(SIZE), Folder::new("short"));
    server.fault(|a| {
        if a.is_probe() {
            Fault::None
        } else {
            Fault::Cut(150_000)
        }
    });
    whole(&server, &folder, folder.request(&server, "/big.iso"), two());
    assert!(server.log().len() > SIZE / 150_000);
}

#[test]
fn a_cookie_stays_with_its_server() {
    let (server, folder) = (Server::new(SIZE), Folder::new("redirect"));
    let port = server.port;
    server.fault(move |a| match a.path.as_str() {
        "/here" => Fault::Redirect("/big.iso".into()),
        // The same server under another name: another host all the same.
        "/away" => Fault::Redirect(format!("http://localhost:{port}/other.iso")),
        "/trap" => Fault::Redirect("file:///etc/passwd".into()),
        _ => Fault::None,
    });
    let signed = |path| {
        let mut request = folder.request(&server, path);
        request.headers.cookie = Some("who=me; quote=\"a\\b\"".into());
        request.headers.authorization = Some("Basic c2VjcmV0".into());
        request
    };
    whole(&server, &folder, signed("/here"), two());
    for asked in server.log() {
        assert_eq!(
            asked.cookie.as_deref(),
            Some("who=me; quote=\"a\\b\""),
            "{asked:?}"
        );
        assert!(asked.authorization.is_some());
    }
    server.set(|s| s.log.clear());
    whole(&server, &folder, signed("/away"), two());
    for asked in server.log() {
        let there = asked.path == "/other.iso";
        assert_eq!(asked.cookie.is_none(), there, "{asked:?}");
        assert_eq!(asked.authorization.is_none(), there, "{asked:?}");
    }
    let status = start(signed("/trap"), two()).wait();
    assert_eq!(status.state, State::Refused(Trouble::Address));
}

#[test]
fn a_site_that_wants_a_sign_in() {
    let (server, folder) = (Server::new(SIZE), Folder::new("cookie"));
    server.fault(|a| match a.cookie.as_deref() {
        Some("session=good") => Fault::None,
        _ => Fault::Status(403),
    });
    let status = start(folder.request(&server, "/big.iso"), two()).wait();
    assert_eq!(status.state, State::Refused(Trouble::Http(403)));
    let mut request = folder.request(&server, "/big.iso");
    request.headers.cookie = Some("session=good".into());
    whole(&server, &folder, request, two());
    assert_eq!(folder.names(), ["big.iso"]);
}

#[test]
fn a_line_break_never_reaches_curl() {
    let (server, folder) = (Server::new(SIZE), Folder::new("newline"));
    let mut request = folder.request(&server, "/big.iso");
    request.headers.cookie = Some("a=1\nurl = \"http://127.0.0.1:1/\"".into());
    let status = start(request, two()).wait();
    assert_eq!(status.state, State::Refused(Trouble::Address));
    assert!(server.log().is_empty());
}

#[test]
fn another_size_is_another_file() {
    let (server, folder) = (Server::new(2000), Folder::new("size"));
    let mut request = folder.request(&server, "/big.iso");
    request.expect_size = Some(SIZE as u64);
    let status = start(request, two()).wait();
    assert_eq!(status.state, State::Refused(Trouble::OtherFile));
    assert!(folder.names().is_empty());
}

#[test]
fn only_parts_refuses_what_cannot_be_split() {
    let (server, folder) = (Server::new(SIZE), Folder::new("onlyparts"));
    let request = |folder: &Folder| {
        let mut r = folder.request(&server, "/big.iso");
        r.only_parts = true;
        r
    };
    let status = start(request(&folder), one()).wait();
    assert_eq!(status.state, State::Refused(Trouble::NoParts), "Boost off");
    server.set(|s| s.ranges = false);
    let status = start(request(&folder), two()).wait();
    assert_eq!(status.state, State::Refused(Trouble::NoParts), "no ranges");
    assert!(folder.names().is_empty());
}

#[test]
fn a_line_that_dies_midway() {
    for (name, fault) in [
        ("stalls", Fault::Stall(40_000)),
        ("silent", Fault::Silent),
        ("refuses", Fault::Status(503)),
    ] {
        let (server, folder) = (Server::new(SIZE), Folder::new(name));
        let dead = Arc::new(AtomicBool::new(false));
        let (now, count) = (dead.clone(), Arc::new(AtomicUsize::new(0)));
        let fault_then = fault.clone();
        server.fault(move |a| {
            // Line B dies with its second part.
            if a.from == std::net::IpAddr::from(B) && !a.is_probe() {
                if count.fetch_add(1, Ordering::SeqCst) >= 1 {
                    now.store(true, Ordering::SeqCst);
                }
                if now.load(Ordering::SeqCst) {
                    return fault_then.clone();
                }
                return Fault::Stall(100_000);
            }
            Fault::None
        });
        server.set(|s| s.pace = Box::new(|_| Duration::from_millis(8)));
        whole(&server, &folder, folder.request(&server, "/big.iso"), two());
        assert!(dead.load(Ordering::SeqCst), "{name}");
    }
}

#[test]
fn both_lines_die_and_come_back() {
    let (server, folder) = (Server::new(SIZE), Folder::new("back"));
    let dead = Arc::new(AtomicBool::new(false));
    let now = dead.clone();
    server.fault(move |_| {
        if now.load(Ordering::SeqCst) {
            Fault::Silent
        } else {
            Fault::None
        }
    });
    // Parts stop in the middle, as with a cable out.
    server.set(|s| s.pace = Box::new(|_| Duration::from_millis(15)));
    let download = start(folder.request(&server, "/big.iso"), two());
    until("under way", || download.status().done > 100_000);
    dead.store(true, Ordering::SeqCst);
    download.pause();
    until("paused", || download.status().state == State::Paused);
    download.resume();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(download.status().state, State::Running);
    dead.store(false, Ordering::SeqCst);
    let status = download.wait();
    assert_eq!(status.state, State::Done);
    same(&server, &folder, &status);
}

#[test]
fn a_dead_server_ends_it_and_leaves_nothing() {
    let (server, folder) = (Server::new(SIZE), Folder::new("dead"));
    server.fault(|a| {
        if a.is_probe() {
            Fault::None
        } else {
            Fault::Silent
        }
    });
    let started = Instant::now();
    let status = start(folder.request(&server, "/big.iso"), two()).wait();
    assert_eq!(status.state, State::Failed(Trouble::NoAnswer));
    assert!(started.elapsed() < Duration::from_secs(15));
    assert!(folder.names().is_empty());
    // And not asked without end: each line waits longer every time.
    assert!(server.log().len() < 30, "{} requests", server.log().len());
}

#[test]
fn a_server_that_refuses_parts_is_left_alone() {
    let (server, folder) = (Server::new(SIZE), Folder::new("refuses"));
    server.fault(|a| {
        if a.is_probe() {
            Fault::None
        } else {
            Fault::Status(503)
        }
    });
    let status = start(folder.request(&server, "/big.iso"), two()).wait();
    assert_eq!(status.state, State::Failed(Trouble::Http(503)));
    assert!(server.log().len() < 30, "{} requests", server.log().len());
    assert!(folder.names().is_empty());
}

#[test]
fn pause_and_go_on() {
    let (server, folder) = (Server::new(SIZE), Folder::new("pause"));
    server.set(|s| s.pace = Box::new(|_| Duration::from_millis(10)));
    let download = start(folder.request(&server, "/big.iso"), two());
    until("under way", || download.status().done > 300_000);
    download.pause();
    until("paused", || download.status().state == State::Paused);
    let (done, asked) = (download.status().done, server.log().len());
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(server.log().len(), asked, "asked while paused");
    assert_eq!(download.status().done, done);
    download.resume();
    let status = download.wait();
    assert_eq!(status.state, State::Done);
    same(&server, &folder, &status);
    let later: u64 = server.log()[asked..]
        .iter()
        .filter_map(|a| a.range)
        .map(|r| r.1 - r.0 + 1)
        .sum();
    assert!(
        later <= SIZE as u64 - done + 64 * 1024,
        "started over: {later}"
    );
}

#[test]
fn pause_without_parts_starts_over() {
    let (server, folder) = (Server::new(SIZE), Folder::new("pauseplain"));
    server.set(|s| {
        s.ranges = false;
        s.pace = Box::new(|_| Duration::from_millis(10));
    });
    let download = start(folder.request(&server, "/big.iso"), two());
    until("under way", || download.status().done > 300_000);
    assert!(!download.status().resumable);
    download.pause();
    until("paused", || download.status().state == State::Paused);
    assert_eq!(download.status().done, 0);
    download.resume();
    let status = download.wait();
    assert_eq!(status.state, State::Done);
    same(&server, &folder, &status);
}

#[test]
fn cancel_removes_the_part() {
    let (server, folder) = (Server::new(SIZE), Folder::new("cancel"));
    server.set(|s| s.pace = Box::new(|_| Duration::from_millis(10)));
    let download = start(folder.request(&server, "/big.iso"), two());
    until("under way", || download.status().done > 100_000);
    assert_eq!(folder.names(), ["big.iso.part"]);
    download.cancel();
    assert_eq!(download.wait().state, State::Cancelled);
    assert!(folder.names().is_empty());
}

#[test]
fn held_until_released() {
    let (server, folder) = (Server::new(SIZE), Folder::new("held"));
    // As a browser's own file that is still there.
    std::fs::write(folder.0.join("big.iso"), "").unwrap();
    let mut request = folder.request(&server, "/big.iso");
    request.hold = true;
    let download = start(request.clone(), two());
    download.wait_until(|s| s.state == State::Held);
    assert_eq!(folder.names(), ["big.iso", "big.iso.part"]);
    std::fs::remove_file(folder.0.join("big.iso")).unwrap();
    download.release();
    let status = download.wait();
    same(&server, &folder, &status);
    assert_eq!(folder.names(), ["big.iso"]);

    let download = start(request, two());
    download.wait_until(|s| s.state == State::Held);
    download.cancel();
    assert_eq!(download.wait().state, State::Cancelled);
    assert_eq!(folder.names(), ["big.iso"]);
}

#[test]
fn a_name_from_the_server_stays_inside_and_takes_no_place() {
    let (server, folder) = (Server::new(2000), Folder::new("names"));
    server.set(|s| s.disposition = Some("attachment; filename=\"../../.ssh/x.iso\"".into()));
    std::fs::write(folder.0.join("x.iso"), "mine").unwrap();
    let status = whole(&server, &folder, folder.request(&server, "/y"), one());
    assert_eq!(status.name, "x (1).iso");
    assert_eq!(folder.names(), ["x (1).iso", "x.iso"]);
    assert_eq!(std::fs::read(folder.0.join("x.iso")).unwrap(), b"mine");
}

#[test]
fn an_empty_file() {
    for ranges in [true, false] {
        let (server, folder) = (Server::new(0), Folder::new("empty"));
        server.set(|s| s.ranges = ranges);
        whole(&server, &folder, folder.request(&server, "/nothing"), two());
    }
}

#[test]
fn no_room_is_said_before_anything() {
    let (server, folder) = (Server::new(2000), Folder::new("space"));
    server.set(|s| s.claim = Some(1 << 60));
    let status = start(folder.request(&server, "/big.iso"), two()).wait();
    assert_eq!(status.state, State::Refused(Trouble::NoSpace));
    assert!(folder.names().is_empty());
}

#[test]
fn the_faster_line_carries_more() {
    let (server, folder) = (Server::new(SIZE), Folder::new("faster"));
    server.set(|s| {
        s.pace = Box::new(|a| {
            Duration::from_millis(if a.from == std::net::IpAddr::from(A) {
                4
            } else {
                80
            })
        });
    });
    let started = Instant::now();
    whole(&server, &folder, folder.request(&server, "/big.iso"), two());
    // Half over the slow line alone would take 2.4 s.
    assert!(
        started.elapsed() < Duration::from_millis(2000),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_line_that_goes_hands_over_its_part() {
    let (server, folder) = (Server::new(SIZE), Folder::new("gone"));
    server.set(|s| s.pace = Box::new(|_| Duration::from_millis(10)));
    let gone = Arc::new(AtomicBool::new(false));
    let now = gone.clone();
    let lines: Lines = Arc::new(move || {
        if now.load(Ordering::SeqCst) {
            Vec::new()
        } else {
            two()()
        }
    });
    let download = start(folder.request(&server, "/big.iso"), lines);
    until("under way", || download.status().done > 200_000);
    gone.store(true, Ordering::SeqCst);
    let status = download.wait();
    assert_eq!(status.state, State::Done);
    same(&server, &folder, &status);
    // The rest came in one request the usual way.
    let last = server.log().last().unwrap().from;
    assert_eq!(last, std::net::IpAddr::from([127, 0, 0, 1]));
}

#[test]
fn a_server_the_lines_cannot_reach() {
    // As one with only IPv6, or one in the same home: the usual way works.
    let (server, folder) = (Server::new(SIZE), Folder::new("unreachable"));
    server.fault(|a| {
        if [A, B].map(std::net::IpAddr::from).contains(&a.from) {
            Fault::Hangup
        } else {
            Fault::None
        }
    });
    // For a browser it is refused before the browser gives its own up.
    let mut request = folder.request(&server, "/big.iso");
    request.only_parts = true;
    let status = start(request, two()).wait();
    assert_eq!(status.state, State::Refused(Trouble::NoAnswer));
    assert!(folder.names().is_empty());
    whole(&server, &folder, folder.request(&server, "/big.iso"), two());
}
