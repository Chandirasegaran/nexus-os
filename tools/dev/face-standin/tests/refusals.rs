//! The face service with the made-up camera and model: what must be refused,
//! first of all, and then what must work. Over the real socket.

use face_standin::{Given, Scenes};
use nexus_auth::face::{self, Camera, Event, Events, Hint, Verdict};
use nexus_faced::{
    Installed,
    engine::Limits,
    server::{self, Authority, Passwords, Service},
    store::Store,
};
use std::{
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

struct Person(Arc<AtomicBool>);

impl Authority for Person {
    fn allows(&self, _: &UnixStream, _: u32, _: &str, _: &dyn Fn() -> bool) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// 0: not used since start-up.
struct Used(Arc<AtomicU64>);

impl Passwords for Used {
    fn used(&self, _: &str) -> Option<u64> {
        Some(self.0.load(Ordering::SeqCst)).filter(|n| *n > 0)
    }
}

struct Test {
    dir: PathBuf,
    socket: PathBuf,
    types_password: Arc<AtomicBool>,
    used: Arc<AtomicU64>,
    me: String,
}

fn me() -> String {
    // SAFETY: always succeeds.
    let uid = unsafe { libc::getuid() };
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap();
    passwd
        .lines()
        .find(|l| l.split(':').nth(2) == Some(&uid.to_string()))
        .and_then(|l| l.split(':').next())
        .expect("the tests need an account")
        .to_owned()
}

impl Test {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nx-face-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("state")).unwrap();
        std::fs::write(dir.join("scene"), "asha").unwrap();
        let t = Self {
            socket: dir.join("sock"),
            types_password: Arc::new(AtomicBool::new(true)),
            used: Arc::new(AtomicU64::new(1)),
            me: me(),
            dir,
        };
        t.start(true);
        t
    }

    fn start(&self, model: bool) {
        let mut given = Given::new();
        if !model {
            given.installed = Installed::No;
        }
        self.serve(given);
    }

    fn serve(&self, given: Given) {
        let _ = std::fs::remove_file(&self.socket);
        let listener = UnixListener::bind(&self.socket).unwrap();
        let service = self.service(given);
        std::thread::spawn(move || server::run(service, listener, None));
    }

    fn service(&self, given: Given) -> Service {
        let mut cameras = Scenes::new(self.dir.join("scene"));
        cameras.pace = Duration::from_millis(2);
        Service {
            store: Store(self.dir.join("state")),
            marker: self.dir.join("camera"),
            passwd: "/etc/passwd".into(),
            cameras: Box::new(cameras),
            models: Box::new(given),
            authority: Box::new(Person(self.types_password.clone())),
            passwords: Box::new(Used(self.used.clone())),
            limits: Limits {
                attempt: Duration::from_millis(600),
                enrol: Duration::from_secs(8),
                gap: Duration::from_millis(5),
                lean: Duration::from_millis(500),
            },
            camera: Default::default(),
            records: Default::default(),
            trying: Default::default(),
            last: Default::default(),
        }
    }

    /// Looks kept for the one account that has any.
    fn looks(&self) -> usize {
        let file = std::fs::read_dir(self.dir.join("state")).unwrap().next().unwrap().unwrap();
        // A version, six facts, a line for each look and the end.
        std::fs::read_to_string(file.path()).unwrap().lines().count() - 8
    }

    fn scene(&self, words: &str) {
        std::fs::write(self.dir.join("scene"), words).unwrap();
    }

    fn verify(&self) -> Verdict {
        face::verify(&self.socket, &self.me, false).unwrap()
    }

    fn status(&self) -> face::Status {
        face::status(&self.socket, &self.me)
    }

    /// Learn whoever the scene shows, turning the head as asked.
    fn enrol(&self, person: &str, add: bool) -> (Vec<Hint>, Event) {
        self.enrol_then(person, add, &format!("{person} back"))
    }

    /// The same, with `back` in view once asked to lean back.
    fn enrol_then(&self, person: &str, add: bool, back: &str) -> (Vec<Hint>, Event) {
        self.scene(person);
        let stream = face::enrol(&self.socket, &self.me, add).unwrap();
        let mut events = Events::new(stream.try_clone().unwrap());
        let mut hints = Vec::new();
        loop {
            match events.next_event().expect("the service stopped") {
                Event::Allowed => face::go(&stream, 1).unwrap(),
                Event::Hint(h) => {
                    hints.push(h);
                    match h {
                        Hint::Left => self.scene(&format!("{person} left")),
                        Hint::Right => self.scene(&format!("{person} right")),
                        Hint::LeanBack => self.scene(back),
                        _ => {}
                    }
                }
                end @ (Event::Done | Event::Failed(_)) => return (hints, end),
                _ => {}
            }
        }
    }

    fn enrolled(name: &str) -> Self {
        let t = Self::new(name);
        let (hints, end) = t.enrol("asha", false);
        assert_eq!(end, Event::Done, "{hints:?}");
        t.scene("asha");
        t
    }

    fn kept(&self) -> usize {
        std::fs::read_dir(self.dir.join("state")).unwrap().count()
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_photo_a_screen_and_a_lamp_that_never_goes_off_are_refused() {
    for scene in ["asha photo", "asha screen", "asha steady"] {
        let t = Test::enrolled(&scene.replace(' ', "-"));
        t.scene(scene);
        assert_eq!(t.verify(), Verdict::No, "{scene}");
    }
}

#[test]
fn a_wrong_person_and_two_people_are_refused() {
    let t = Test::enrolled("wrong");
    t.scene("bala");
    assert_eq!(t.verify(), Verdict::No);
    t.scene("asha bala");
    assert_eq!(t.verify(), Verdict::Nobody);
}

#[test]
fn nothing_to_see_is_no_yes_and_costs_no_try() {
    let t = Test::enrolled("nothing");
    for (scene, said) in [("", Verdict::Nobody), ("asha dark", Verdict::Dark), ("asha unplugged", Verdict::Camera)] {
        t.scene(scene);
        for _ in 0..4 {
            assert_eq!(t.verify(), said, "{scene}");
        }
    }
    t.scene("asha");
    assert_eq!(t.verify(), Verdict::Yes);
}

#[test]
fn the_lock_screen_is_told_why_and_a_far_face_costs_no_try() {
    let t = Test::new("why");
    assert_eq!(t.enrol("asha", false).1, Event::Done);
    let last = || face::last(&t.socket, &t.me);
    assert_eq!(last(), Some(Verdict::Off), "nothing was looked at yet");
    for (scene, verdict) in [("asha far", Verdict::Far), ("asha dark", Verdict::Dark)] {
        t.scene(scene);
        // More often than the three tries there are.
        for _ in 0..4 {
            assert_eq!(t.verify(), verdict);
        }
        assert_eq!(last(), Some(verdict));
    }
    t.scene("asha");
    assert_eq!(t.verify(), Verdict::Yes);
    assert_eq!(last(), Some(Verdict::Yes));
    // SAFETY: always succeeds.
    if unsafe { libc::getuid() } != 0 {
        assert_eq!(face::last(&t.socket, "root"), None);
    }
}

#[test]
fn three_failures_leave_the_password_only() {
    let t = Test::enrolled("tries");
    t.scene("bala");
    assert_eq!(t.verify(), Verdict::No);
    assert_eq!(t.verify(), Verdict::No);
    assert_eq!(t.verify(), Verdict::Locked);
    t.scene("asha");
    assert_eq!(t.verify(), Verdict::Locked);
    assert!(!face::offer(&t.socket, &t.me));
    // A restart of the service forgets nothing.
    t.start(true);
    assert_eq!(t.verify(), Verdict::Locked);
    // Only the password does.
    t.used.store(2, Ordering::SeqCst);
    assert_eq!(t.verify(), Verdict::Yes);
}

#[test]
fn before_the_password_was_used_nothing_is_looked_at() {
    let t = Test::enrolled("start");
    t.used.store(0, Ordering::SeqCst);
    assert_eq!(t.verify(), Verdict::PasswordFirst);
    assert!(!face::offer(&t.socket, &t.me));
}

#[test]
fn damaged_files_are_said_and_a_model_that_fails_opens_nothing() {
    let t = Test::new("files");
    assert_eq!(t.enrol("asha", false).1, Event::Done);
    t.scene("asha");
    // Damaged: off for everything, and Settings can say why.
    let mut given = Given::new();
    given.installed = Installed::Damaged;
    t.serve(given);
    assert_eq!(t.status().camera, Camera::Damaged);
    assert_eq!((t.status().enrolled, t.status().admin), (false, false));
    assert!(!face::offer(&t.socket, &t.me));
    assert_eq!(t.verify(), Verdict::Off);
    t.scene("no-camera");
    assert_eq!(t.status().camera, Camera::None);
    // Fine when asked about, but it will not load: never a yes, and no try lost.
    t.scene("asha");
    let mut given = Given::new();
    given.loads = false;
    t.serve(given);
    for _ in 0..5 {
        assert_eq!(t.verify(), Verdict::Off);
    }
    assert_eq!(t.enrol("asha", true).1, Event::Failed("model".into()));
    t.start(true);
    assert_eq!(t.verify(), Verdict::Yes);
}

#[test]
fn no_camera_an_ordinary_camera_or_no_model_shows_nothing() {
    let t = Test::enrolled("camera");
    for (scene, camera) in [("asha no-camera", Camera::None), ("asha webcam", Camera::Ordinary)] {
        t.scene(scene);
        let s = t.status();
        assert_eq!((s.camera, s.enrolled), (camera, false), "{scene}");
        assert!(!face::offer(&t.socket, &t.me));
        assert_eq!(t.verify(), Verdict::Off);
        assert_eq!(t.enrol(scene, false).1, Event::Failed("camera".into()));
    }
    t.scene("asha");
    t.start(false);
    assert_eq!(t.status(), face::Status::default());
    assert_eq!(t.verify(), Verdict::Off);
}

#[test]
fn without_the_password_nothing_is_learned_or_allowed() {
    let t = Test::new("nopassword");
    t.types_password.store(false, Ordering::SeqCst);
    assert_eq!(t.enrol("asha", false).1, Event::Failed("password".into()));
    assert_eq!(t.kept(), 0);
    assert_eq!(face::try_it(&t.socket, &t.me), Some(Verdict::Off));
    t.types_password.store(true, Ordering::SeqCst);
    assert_eq!(t.enrol("asha", false).1, Event::Done);
    t.types_password.store(false, Ordering::SeqCst);
    assert!(!face::set_admin(&t.socket, &t.me, true));
    assert!(!t.status().admin);
}

#[test]
fn the_camera_stays_shut_until_the_person_is_ready() {
    let t = Test::new("ready");
    for said in [None, Some(&b"no\n"[..]), Some(b"go\n"), Some(b"go -1\n"), Some(b"a line much longer than any\n")] {
        let mut stream = face::enrol(&t.socket, &t.me, false).unwrap();
        let mut events = Events::new(stream.try_clone().unwrap());
        assert_eq!(events.next_event(), Some(Event::Allowed));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!t.dir.join("camera").exists());
        match said {
            Some(words) => {
                std::io::Write::write_all(&mut stream, words).unwrap();
                assert_eq!(events.next_event(), Some(Event::Failed("cancelled".into())));
            }
            None => stream.shutdown(std::net::Shutdown::Both).unwrap(),
        }
    }
    assert_eq!(t.kept(), 0);
}

#[test]
fn a_camera_is_chosen_and_tried_first() {
    let t = Test::new("choose");
    t.scene("asha second");
    let all = face::cameras(&t.socket, &t.me);
    let named: Vec<_> = all.iter().map(|l| (l.number, l.infrared)).collect();
    assert_eq!(named, [(0, false), (1, true), (2, true)]);
    let stream = face::enrol(&t.socket, &t.me, false).unwrap();
    let mut events = Events::new(stream.try_clone().unwrap());
    assert_eq!(events.next_event(), Some(Event::Allowed));
    let mut until = |wanted: Hint| loop {
        match events.next_event().expect("the service stopped") {
            Event::Hint(h) if h == wanted => return,
            Event::Hint(_) | Event::Picture { .. } => {}
            other => panic!("{other:?} while trying a camera"),
        }
    };
    face::test(&stream, 1).unwrap();
    until(Hint::Ready);
    t.scene("asha second far");
    until(Hint::Closer);
    t.scene("asha second steady");
    until(Hint::NoLamp);
    // The other one, without giving the password again.
    t.scene("asha second");
    face::test(&stream, 2).unwrap();
    until(Hint::Ready);
    assert_eq!(t.kept(), 0, "trying a camera learned something");
    face::go(&stream, 2).unwrap();
    loop {
        match events.next_event().expect("the service stopped") {
            Event::Hint(Hint::Left) => t.scene("asha second left"),
            Event::Hint(Hint::Right) => t.scene("asha second right"),
            Event::Hint(Hint::LeanBack) => t.scene("asha second back"),
            Event::Done => break,
            Event::Failed(why) => panic!("{why}"),
            _ => {}
        }
    }
    t.scene("asha second");
    assert_eq!(t.verify(), Verdict::Yes);
    // Without that camera the other one is not asked.
    t.scene("asha");
    assert_eq!(t.verify(), Verdict::Off);
    // An ordinary camera, or one that is not there, learns nothing.
    for number in [0, 7] {
        let stream = face::enrol(&t.socket, &t.me, false).unwrap();
        let mut events = Events::new(stream.try_clone().unwrap());
        assert_eq!(events.next_event(), Some(Event::Allowed));
        face::test(&stream, number).unwrap();
        assert_eq!(events.next_event(), Some(Event::Failed("camera".into())));
    }
}

#[test]
fn giving_up_keeps_nothing() {
    let t = Test::new("cancel");
    let stream = face::enrol(&t.socket, &t.me, false).unwrap();
    let mut events = Events::new(stream.try_clone().unwrap());
    assert_eq!(events.next_event(), Some(Event::Allowed));
    face::go(&stream, 1).unwrap();
    loop {
        if matches!(events.next_event(), Some(Event::Progress(p)) if p > 0) {
            break;
        }
    }
    stream.shutdown(std::net::Shutdown::Both).unwrap();
    let start = Instant::now();
    while t.dir.join("camera").exists() && start.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!t.dir.join("camera").exists(), "the camera stayed on");
    assert_eq!(t.kept(), 0);
}

#[test]
fn a_missing_or_dead_service_is_never_a_yes() {
    let gone = Path::new("/nonexistent/sock");
    assert!(face::verify(gone, "asha", false).is_err());
    // One that hangs up without a word, and one that talks nonsense.
    let dir = std::env::temp_dir().join(format!("nx-face-dead-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (i, said) in ["", "yes", "yes please\n", "ok\n"].into_iter().enumerate() {
        let path = dir.join(format!("{i}"));
        let listener = UnixListener::bind(&path).unwrap();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut s, _) = listener.accept().unwrap();
            let mut request = [0; 64];
            let _ = s.read(&mut request);
            let _ = s.write_all(said.as_bytes());
        });
        assert!(!matches!(face::verify(&path, "asha", false), Ok(Verdict::Yes)), "{said:?}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn somebody_else_cannot_be_added_and_others_are_out_of_reach() {
    let t = Test::enrolled("add");
    let stream = face::enrol(&t.socket, &t.me, true).unwrap();
    let mut events = Events::new(stream.try_clone().unwrap());
    assert_eq!(events.next_event(), Some(Event::Allowed));
    t.scene("bala");
    face::go(&stream, 1).unwrap();
    let said = loop {
        match events.next_event().expect("the service stopped") {
            Event::Hint(Hint::Changed) => break true,
            Event::Done => break false,
            _ => {}
        }
    };
    assert!(said);
    stream.shutdown(std::net::Shutdown::Both).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    t.scene("bala");
    assert_eq!(t.verify(), Verdict::No);
    // SAFETY: always succeeds.
    if unsafe { libc::getuid() } != 0 {
        assert!(face::verify(&t.socket, "root", false).is_err());
    }
}

#[test]
fn it_learns_knows_and_forgets() {
    let t = Test::new("good");
    let (hints, end) = t.enrol("asha", false);
    assert_eq!(end, Event::Done);
    for h in [Hint::Straight, Hint::Left, Hint::Right] {
        assert!(hints.contains(&h), "{hints:?}");
    }
    t.scene("asha");
    assert_eq!(t.verify(), Verdict::Yes);
    assert!(face::offer(&t.socket, &t.me));
    assert_eq!(face::try_it(&t.socket, &t.me), Some(Verdict::Yes));
    assert_eq!((t.status().enrolled, t.status().admin), (true, false));
    assert_eq!(t.enrol("asha", true).1, Event::Done);
    assert!(face::set_admin(&t.socket, &t.me, true));
    assert!(t.status().admin);
    // Switching it off only takes a way in away: no password asked.
    t.types_password.store(false, Ordering::SeqCst);
    assert!(face::set_admin(&t.socket, &t.me, false));
    assert!(!t.status().admin);
    assert!(face::remove(&t.socket, &t.me));
    assert_eq!(t.kept(), 0);
    t.scene("asha");
    assert_eq!(t.verify(), Verdict::Off);
}

#[test]
fn the_hints_say_what_is_wrong() {
    let t = Test::new("hints");
    for (scene, hint) in [
        ("asha far", Hint::Closer),
        ("asha near", Hint::Back),
        ("asha dark", Hint::Dark),
        ("asha bala", Hint::OnePerson),
        ("asha photo", Hint::NotLive),
    ] {
        t.scene(scene);
        let stream = face::enrol(&t.socket, &t.me, false).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut events = Events::new(stream.try_clone().unwrap());
        assert_eq!(events.next_event(), Some(Event::Allowed));
        face::go(&stream, 1).unwrap();
        loop {
            match events.next_event().expect("no hint") {
                Event::Hint(h) => {
                    assert_eq!(h, hint, "{scene}");
                    break;
                }
                Event::Progress(_) => panic!("{scene} was learned"),
                _ => {}
            }
        }
        stream.shutdown(std::net::Shutdown::Both).unwrap();
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(t.kept(), 0);
}

#[test]
fn a_new_face_is_learned_close_and_leaning_back() {
    let t = Test::new("lean");
    let (hints, end) = t.enrol("asha", false);
    assert_eq!(end, Event::Done, "{hints:?}");
    assert!(hints.contains(&Hint::LeanBack) && !hints.contains(&Hint::NearOnly), "{hints:?}");
    assert_eq!(t.looks(), 12);
    for scene in ["asha", "asha back"] {
        t.scene(scene);
        assert_eq!(t.verify(), Verdict::Yes, "{scene}");
    }
    // Looks added later are taken where the person sits, without leaning.
    let (hints, end) = t.enrol("asha", true);
    assert_eq!(end, Event::Done);
    assert!(!hints.contains(&Hint::LeanBack), "{hints:?}");
    assert_eq!(t.looks(), 21);
    // Never more than the most that are kept.
    for _ in 0..3 {
        assert_eq!(t.enrol("asha", true).1, Event::Done);
    }
    assert_eq!(t.looks(), nexus_faced::store::LOOKS);
}

#[test]
fn who_cannot_lean_back_is_still_set_up() {
    let t = Test::new("nolean");
    let (hints, end) = t.enrol_then("asha", false, "asha");
    assert_eq!(end, Event::Done, "{hints:?}");
    let asked = hints.iter().position(|h| *h == Hint::LeanBack).expect("not asked");
    assert!(hints[asked..].contains(&Hint::NearOnly), "{hints:?}");
    assert_eq!(t.looks(), 9);
    t.scene("asha");
    assert_eq!(t.verify(), Verdict::Yes);
    // Who sits about as far as a face is judged is not asked at all.
    let (hints, end) = t.enrol("asha back", false);
    assert_eq!(end, Event::Done, "{hints:?}");
    assert!(!hints.contains(&Hint::LeanBack) && !hints.contains(&Hint::NearOnly), "{hints:?}");
    assert_eq!(t.looks(), 9);
}

#[test]
fn nobody_else_and_no_picture_is_learned_from_further_away() {
    for (i, back) in ["bala back", "asha back photo", "asha back screen", "asha bala", "asha far", ""]
        .into_iter()
        .enumerate()
    {
        let t = Test::new(&format!("other-{i}"));
        let (hints, end) = t.enrol_then("asha", false, back);
        assert_eq!(end, Event::Done, "{back}: {hints:?}");
        assert!(hints.contains(&Hint::NearOnly), "{back}: {hints:?}");
        assert_eq!(t.looks(), 9, "{back}");
        assert_eq!(hints.contains(&Hint::Changed), back == "bala back", "{back}: {hints:?}");
        t.scene("bala back");
        assert_eq!(t.verify(), Verdict::No, "{back}");
    }
}

#[test]
fn the_numbers_are_for_root_alone_and_count_nothing() {
    use std::io::Read;
    let t = Test::enrolled("measure");
    let service = t.service(Given::new());
    let ask = |peer: u32, name: &str| {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let reading = std::thread::spawn(move || {
            let mut said = String::new();
            (&ours).read_to_string(&mut said).unwrap();
            said
        });
        service.answer(&theirs, peer, &["measure", name]);
        drop(theirs);
        reading.join().unwrap()
    };
    // An account asking about itself.
    assert_eq!(ask(65534, "nobody"), "denied\n");
    let file = std::fs::read_dir(t.dir.join("state")).unwrap().next().unwrap().unwrap().path();
    let before = std::fs::read(&file).unwrap();
    let said = ask(0, &t.me);
    assert_eq!(said.lines().count(), 10, "{said}");
    for word in ["face 120 of 320", "added ", "near ", "depth ", "likeness ", "live true"] {
        assert!(said.contains(word), "{word}: {said}");
    }
    assert!(!said.contains(&t.me), "a name: {said}");
    assert_eq!(std::fs::read(&file).unwrap(), before, "measuring changed the face data");
    assert!(!t.dir.join("camera").exists());
}

/// The stand-in must not be able to reach a user.
#[test]
fn the_stand_in_is_not_shipped() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap();
    assert!(!read("crates/nexus-faced/Cargo.toml").contains("standin"));
    let bins = read("tools/iso/build-bins.sh");
    let installed = bins.lines().filter(|l| !l.trim_start().starts_with('#') && !l.contains("grep"));
    assert!(installed.into_iter().all(|l| !l.contains("face-standin")));
    assert!(!read("tools/deb/stage.sh").contains("standin"));
}
