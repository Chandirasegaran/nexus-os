//! The two published model files, run for real. No picture of a person: only
//! empty pictures, noise and a face drawn here by arithmetic.
//!
//! They are not in git, so these tests are ignored unless asked for, with a
//! folder that holds the two files:
//!   NEXUS_FACE_MODELS=/folder cargo test --release -p nexus-faced --test real_models -- --ignored

use nexus_faced::{
    Frame, Installed, Models,
    model::{DETECTOR, Folder, RECOGNISER, Runtime, Tensor, Tract},
};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

fn given() -> PathBuf {
    std::env::var_os("NEXUS_FACE_MODELS")
        .expect("set NEXUS_FACE_MODELS to the folder with the two files")
        .into()
}

/// A copy that only the account running this can change.
fn copy(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nx-face-real-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    for f in [DETECTOR.name, RECOGNISER.name] {
        fs::copy(given().join(f), dir.join(f)).unwrap();
        fs::set_permissions(dir.join(f), fs::Permissions::from_mode(0o644)).unwrap();
    }
    dir
}

fn models(dir: PathBuf) -> Folder {
    // SAFETY: always succeeds.
    let me = unsafe { libc::getuid() };
    Folder::new(dir, me, [DETECTOR, RECOGNISER], Box::new(Tract))
}

fn frame(pixels: Vec<u8>) -> Frame {
    Frame { width: 640, height: 360, pixels }
}

/// The same numbers every time.
fn noise(mut state: u32, count: usize) -> Vec<u8> {
    (0..count)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as u8
        })
        .collect()
}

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
    frame(pixels)
}

#[test]
#[ignore = "needs the two model files"]
fn the_published_files_pass_the_check_and_a_changed_one_does_not() {
    let dir = copy("check");
    let folder = models(dir.clone());
    assert!(matches!(folder.installed(), Installed::Yes(_)));
    let file = dir.join(RECOGNISER.name);
    let mut bytes = fs::read(&file).unwrap();
    bytes[20_000_000] ^= 1;
    fs::write(&file, &bytes).unwrap();
    assert_eq!(folder.installed(), Installed::Damaged);
    assert!(folder.load().err().is_some_and(|w| w.contains("checksum")));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "needs the two model files"]
fn empty_pictures_and_noise_hold_no_face() {
    let dir = copy("empty");
    let model = models(dir.clone()).load().unwrap();
    for level in [0, 8, 40, 128, 255] {
        assert_eq!(model.detect(&frame(vec![level; 640 * 360])), [], "level {level}");
    }
    for seed in 1..=5 {
        assert_eq!(model.detect(&frame(noise(seed, 640 * 360))), [], "noise {seed}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "needs the two model files"]
fn a_drawn_face_is_found_where_it_was_drawn() {
    let dir = copy("drawn");
    let model = models(dir.clone()).load().unwrap();
    for (cx, cy, half) in [(320.0, 180.0, 110.0), (200.0, 170.0, 90.0), (440.0, 190.0, 100.0)] {
        let picture = drawn(cx, cy, half);
        let faces = model.detect(&picture);
        assert_eq!(faces.len(), 1, "drawn at {cx} {cy}");
        let f = faces[0];
        let (mx, my) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
        assert!((mx - cx).abs() < 0.25 * half && (my - cy).abs() < 0.4 * half, "{f:?} at {cx} {cy}");
        assert!(f.width > half && f.width < 2.2 * half, "{f:?}");
        assert!(f.yaw.abs() < 8.0, "{f:?}");
        let numbers = model.embed(&picture, &f).expect("numbers");
        assert_eq!(numbers.len(), 128);
        let length: f32 = numbers.iter().map(|x| x * x).sum();
        assert!((length - 1.0).abs() < 1e-3);
        assert_eq!(model.embed(&picture, &f), Some(numbers));
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "needs the two model files"]
fn the_recogniser_answers_and_differs_with_what_it_is_shown() {
    let bytes = fs::read(given().join(RECOGNISER.name)).unwrap();
    let network = Tract.open(&bytes, &[1, 3, 112, 112]).unwrap();
    let run = |seed| {
        let data = noise(seed, 3 * 112 * 112).into_iter().map(f32::from).collect();
        let out = network.run(&Tensor { shape: vec![1, 3, 112, 112], data }, &[]).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].shape, [1, 128]);
        assert!(out[0].data.iter().all(|x| x.is_finite()));
        out[0].data.clone()
    };
    assert_eq!(run(1), run(1));
    assert_ne!(run(1), run(2));
}
