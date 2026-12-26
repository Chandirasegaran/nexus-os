//! What the real models cost, through the real service, with a camera that
//! shows a drawn face. Not a test; never shipped.
//!   cargo run --release -p face-standin --example measure -- FOLDER

use nexus_auth::face::{self, Verdict};
use nexus_faced::{
    Cameras, Frame, Lens, Models, Stream,
    engine::Limits,
    model::{DETECTOR, Folder, RECOGNISER, Tract},
    server::{self, Authority, Passwords, Service},
    store::{Record, Store},
};
use std::{
    io,
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering}},
    time::{Duration, Instant},
};

/// Ovals for a head, eyes, brows, a nose and a mouth, softly edged.
fn drawn(cx: f32, cy: f32, half: f32) -> Frame {
    let mut pixels = vec![40u8; 640 * 360];
    for y in 0..360 {
        for x in 0..640 {
            let (u, v) = ((x as f32 - cx) / half, (y as f32 - cy) / half);
            let oval = |ox: f32, oy: f32, w: f32, h: f32| {
                let r = (((u - ox) / w).powi(2) + ((v - oy) / h).powi(2)).sqrt();
                ((1.0 - r) * 6.0 + 0.5).clamp(0.0, 1.0)
            };
            let mut value = 40.0;
            let mut paint = |amount: f32, with: f32| value += (with - value) * amount;
            paint(oval(0.0, -0.18, 0.86, 1.15), 55.0); // hair
            paint(oval(0.0, 0.05, 0.74, 1.0), 185.0 - 40.0 * u * u - 20.0 * v * v);
            for side in [-1.0, 1.0] {
                paint(oval(side * 0.32, -0.34, 0.22, 0.06), 85.0); // brow
                paint(oval(side * 0.31, -0.17, 0.18, 0.09), 205.0); // eye
                paint(oval(side * 0.31, -0.17, 0.075, 0.075), 35.0); // pupil
                paint(oval(side * 0.1, 0.27, 0.05, 0.035), 95.0); // nostril
            }
            paint(oval(0.0, 0.08, 0.07, 0.24), 205.0); // nose
            paint(oval(0.0, 0.52, 0.3, 0.085), 100.0); // mouth
            paint(oval(0.0, 0.52, 0.27, 0.018), 55.0);
            pixels[y * 640 + x] = value as u8;
        }
    }
    Frame { width: 640, height: 360, pixels }
}

/// The drawn face with the lamp on and off, or an empty room.
struct Drawn(Arc<AtomicBool>);

struct Pictures {
    face: bool,
    lit: bool,
}

impl Stream for Pictures {
    fn next_frame(&mut self) -> io::Result<Frame> {
        std::thread::sleep(Duration::from_millis(33));
        self.lit = !self.lit;
        let mut f = drawn(320.0, 180.0, 110.0);
        if !self.face {
            f.pixels.fill(40);
        }
        if !self.lit {
            f.pixels.iter_mut().for_each(|p| *p /= 4);
        }
        Ok(f)
    }
}

impl Cameras for Drawn {
    fn list(&self) -> Vec<Lens> {
        vec![Lens { name: "Drawn".into(), id: "drawn".into(), infrared: true }]
    }
    fn open(&self, _: &str) -> io::Result<Box<dyn Stream>> {
        Ok(Box::new(Pictures { face: self.0.load(Ordering::SeqCst), lit: false }))
    }
}

struct Anyone;

impl Authority for Anyone {
    fn allows(&self, _: &UnixStream, _: u32, _: &str, _: &dyn Fn() -> bool) -> bool {
        true
    }
}

impl Passwords for Anyone {
    fn used(&self, _: &str) -> Option<u64> {
        Some(1)
    }
}

/// Memory this process has to itself and its share of the rest, in MB.
fn pss() -> f64 {
    let text = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let kb: f64 = text
        .lines()
        .find_map(|l| l.strip_prefix("Pss:"))
        .and_then(|l| l.split_whitespace().next()?.parse().ok())
        .unwrap_or(0.0);
    kb / 1024.0
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let folder = PathBuf::from(std::env::args().nth(1).ok_or("the folder of the models")?);
    // SAFETY: always succeeds.
    let uid = unsafe { libc::getuid() };
    let models = || Folder::new(folder.clone(), uid, [DETECTOR, RECOGNISER], Box::new(Tract));

    println!("before anything: {:.1} MB", pss());
    let t = Instant::now();
    let m = models();
    m.installed();
    println!("checking both files: {:.0} ms, after it {:.1} MB", ms(t), pss());
    let mut loads = Vec::new();
    let mut picture = drawn(320.0, 180.0, 110.0);
    let looks;
    {
        for _ in 0..4 {
            let t = Instant::now();
            let one = m.load()?;
            loads.push(ms(t));
            drop(one);
        }
        let t = Instant::now();
        let model = m.load()?;
        loads.push(ms(t));
        println!("loading, five times: {loads:.0?} ms; loaded {:.1} MB", pss());
        let t = Instant::now();
        for _ in 0..19 {
            model.detect(&picture);
        }
        let found = model.detect(&picture)[0];
        println!("finding a face: {:.1} ms each", ms(t) / 20.0);
        let t = Instant::now();
        for _ in 0..19 {
            model.embed(&picture, &found);
        }
        let numbers = model.embed(&picture, &found).ok_or("no numbers")?;
        println!("numbers of a face (finds it again first): {:.1} ms each; {:.1} MB", ms(t) / 20.0, pss());
        looks = vec![numbers];
        picture.pixels.fill(0);
    }
    // SAFETY: only hands free memory back.
    unsafe { libc::malloc_trim(0) };
    println!("model dropped: {:.1} MB", pss());

    let dir = std::env::temp_dir().join(format!("nx-face-measure-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("state"))?;
    let passwd = std::fs::read_to_string("/etc/passwd")?;
    let me = passwd
        .lines()
        .find(|l| l.split(':').nth(2) == Some(&uid.to_string()))
        .and_then(|l| l.split(':').next())
        .ok_or("no account")?
        .to_owned();
    let store = Store(dir.join("state"));
    store.write(uid, &Record {
        name: me.clone(),
        camera: "drawn".into(),
        model: match m.installed() {
            nexus_faced::Installed::Yes(id) => id,
            other => return Err(format!("{other:?}").into()),
        },
        admin: false,
        fails: 0,
        stamp: 1,
        looks,
    })?;
    let socket = dir.join("sock");
    let listener = UnixListener::bind(&socket)?;
    let face_there = Arc::new(AtomicBool::new(true));
    let service = Service {
        store,
        marker: dir.join("camera"),
        passwd: "/etc/passwd".into(),
        cameras: Box::new(Drawn(face_there.clone())),
        models: Box::new(models()),
        authority: Box::new(Anyone),
        passwords: Box::new(Anyone),
        limits: Limits::default(),
        camera: Default::default(),
        records: Default::default(),
        trying: Default::default(),
        last: Default::default(),
    };
    std::thread::spawn(move || server::run(service, listener, None));
    face::status(&socket, &me);
    println!("service asked for its status, at rest: {:.1} MB", pss());
    let peak = Arc::new(AtomicU64::new(0));
    let watch = peak.clone();
    std::thread::spawn(move || loop {
        watch.fetch_max((pss() * 10.0) as u64, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(5));
    });
    for (there, want) in [(true, Verdict::Yes), (true, Verdict::Yes), (false, Verdict::Nobody)] {
        face_there.store(there, Ordering::SeqCst);
        peak.store(0, Ordering::SeqCst);
        let t = Instant::now();
        let said = face::verify(&socket, &me, false)?;
        let took = ms(t);
        std::thread::sleep(Duration::from_millis(200));
        println!(
            "a look ({want:?} wanted): {said:?} after {took:.0} ms; peak {:.1} MB, after it {:.1} MB",
            peak.load(Ordering::SeqCst) as f64 / 10.0,
            pss()
        );
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
