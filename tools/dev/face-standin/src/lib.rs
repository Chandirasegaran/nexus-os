//! TESTS ONLY. A camera that draws its own pictures from a few words, and a
//! "model" that reads them. It knows nothing about real faces and accepts what
//! a text file says, so it must never reach a user: it is a program of its
//! own, not a switch of `nexus-faced`, and no packaging script lists it.
//!
//! The scene is words in a file, such as `asha`, `asha photo`, `bala far`.

use nexus_faced::{Cameras, Found, Frame, Installed, Lens, Model, Models, Stream};
use std::{
    fs::File,
    io,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

/// In the program's bytes, so that a build can check it was left out.
pub const MARKER: &str = "NEXUS-FACE-STANDIN-TEST-ONLY";

pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 240;

const PEOPLE: [&str; 3] = ["asha", "bala", "chitra"];
/// Signs of a 4 by 4 grid, one row for each person; no two are alike.
const PATTERNS: [[f32; 16]; 3] = [
    [1., -1., 1., -1., 1., -1., 1., -1., 1., -1., 1., -1., 1., -1., 1., -1.],
    [1., 1., -1., -1., 1., 1., -1., -1., 1., 1., -1., -1., 1., 1., -1., -1.],
    [1., 1., 1., 1., -1., -1., -1., -1., 1., 1., 1., 1., -1., -1., -1., -1.],
];
/// How strong a person's pattern is, and the light of an empty face.
const STRENGTH: f32 = 22.0;

#[derive(Debug, Clone, Copy, Default)]
pub struct Scene {
    /// Faces in view, by the number of the person.
    pub people: [Option<usize>; 2],
    /// A flat picture: the lamp lights it like everything beside it.
    pub photo: bool,
    /// A screen: the lamp adds nothing.
    pub screen: bool,
    /// No light at all, as when the lamp is off.
    pub dark: bool,
    pub far: bool,
    pub near: bool,
    /// Leaning back: smaller, and still near enough to be judged.
    pub back: bool,
    pub yaw: f32,
}

impl Scene {
    pub fn parse(words: &str) -> Self {
        let mut s = Self::default();
        for word in words.split_whitespace() {
            match word {
                "photo" => s.photo = true,
                "screen" => s.screen = true,
                "dark" => s.dark = true,
                "far" => s.far = true,
                "near" => s.near = true,
                "back" => s.back = true,
                "left" => s.yaw = 15.0,
                "right" => s.yaw = -15.0,
                name => {
                    if let Some(n) = PEOPLE.iter().position(|p| *p == name) {
                        let free = usize::from(s.people[0].is_some());
                        s.people[free] = Some(n);
                    }
                }
            }
        }
        s
    }

    fn side(&self) -> f32 {
        if self.far {
            50.0
        } else if self.near {
            230.0
        } else if self.back {
            80.0
        } else {
            120.0
        }
    }

    fn boxes(&self) -> Vec<(usize, f32, f32, f32)> {
        let side = self.side();
        let both = self.people[1].is_some();
        self.people
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let middle = if both { 90.0 + 140.0 * i as f32 } else { 160.0 };
                let side = if both { 90.0 } else { side };
                Some(((*p)?, middle, 120.0, side))
            })
            .collect()
    }

    /// One picture, with the lamp on or off.
    pub fn frame(&self, lit: bool) -> Frame {
        let lamp = lit && !self.screen;
        let mut pixels = vec![if lamp { 30 } else { 22 }; WIDTH * HEIGHT];
        if self.dark {
            pixels.fill(8);
        } else {
            for (person, cx, cy, side) in self.boxes() {
                let half = side / 2.0;
                for y in 0..HEIGHT {
                    for x in 0..WIDTH {
                        let (dx, dy) = ((x as f32 - cx) / half, (y as f32 - cy) / half);
                        let r = dx * dx + dy * dy;
                        // A sheet of paper is a rectangle wider than the face.
                        let on_sheet = self.photo && dx.abs() < 1.9 && dy.abs() < 1.9;
                        let pattern = if r < 1.0 {
                            let cell = ((dy + 1.0) * 2.0) as usize * 4 + ((dx + 1.0) * 2.0) as usize;
                            PATTERNS[person][cell.min(15)] * STRENGTH
                        } else {
                            0.0
                        };
                        let value = if self.screen && r < 1.0 {
                            // The same with and without the lamp.
                            160.0 + pattern
                        } else if on_sheet {
                            if lamp { 170.0 + pattern } else { 60.0 + pattern }
                        } else if r < 1.0 {
                            if lamp { 190.0 - 80.0 * r + pattern } else { 40.0 + pattern }
                        } else {
                            continue;
                        };
                        pixels[y * WIDTH + x] = value.clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        // What the stand-in model cannot see in such pictures, told in one place.
        pixels[0] = (128.0 + self.yaw) as u8;
        pixels[1] = u8::from(self.people[0].is_some()) + u8::from(self.people[1].is_some());
        pixels[2] = self.side() as u8;
        Frame { width: WIDTH, height: HEIGHT, pixels }
    }
}

/// Reads the pictures of [`Scene::frame`].
pub struct StandIn;

impl Model for StandIn {
    fn id(&self) -> String {
        MARKER.to_owned()
    }

    fn detect(&self, picture: &Frame) -> Vec<Found> {
        let count = picture.pixels.get(1).copied().unwrap_or(0);
        let yaw = f32::from(picture.pixels.first().copied().unwrap_or(128)) - 128.0;
        let side = match count {
            2 => 90.0,
            _ => f32::from(picture.pixels.get(2).copied().unwrap_or(0)),
        };
        (0..count.min(2))
            .map(|i| {
                let middle = if count == 2 { 90.0 + 140.0 * f32::from(i) } else { 160.0 };
                Found { x: middle - side / 2.0, y: 120.0 - side / 2.0, width: side, height: side, yaw }
            })
            .collect()
    }

    fn embed(&self, picture: &Frame, face: &Found) -> Option<Vec<f32>> {
        let mut cells = [0.0f32; 16];
        let half = face.width / 2.0;
        let mut counts = [0.0f32; 16];
        for y in 0..picture.height {
            for x in 0..picture.width {
                let dx = (x as f32 - face.x - half) / half;
                let dy = (y as f32 - face.y - half) / half;
                let r = dx * dx + dy * dy;
                if r >= 1.0 || (x < 3 && y == 0) {
                    continue;
                }
                let cell = (((dy + 1.0) * 2.0) as usize * 4 + ((dx + 1.0) * 2.0) as usize).min(15);
                // Without the roundness that every face has.
                cells[cell] += f32::from(picture.pixels[y * picture.width + x]) + 80.0 * r;
                counts[cell] += 1.0;
            }
        }
        for (c, n) in cells.iter_mut().zip(counts) {
            *c /= n.max(1.0);
        }
        let mean = cells.iter().sum::<f32>() / 16.0;
        let length = cells.iter().map(|c| (c - mean) * (c - mean)).sum::<f32>().sqrt();
        (length > 1.0).then(|| cells.iter().map(|c| (c - mean) / length).collect())
    }

    fn threshold(&self) -> f32 {
        0.8
    }
}

/// The stand-in model, as the service finds it: there, damaged, absent, or
/// there but failing to load.
pub struct Given {
    pub installed: Installed,
    pub loads: bool,
}

impl Given {
    pub fn new() -> Self {
        Self { installed: Installed::Yes(MARKER.to_owned()), loads: true }
    }
}

impl Default for Given {
    fn default() -> Self {
        Self::new()
    }
}

impl Models for Given {
    fn installed(&self) -> Installed {
        self.installed.clone()
    }

    fn load(&self) -> Result<Box<dyn Model>, String> {
        if self.loads && matches!(self.installed, Installed::Yes(_)) {
            Ok(Box::new(StandIn))
        } else {
            Err("the stand-in was told not to load".to_owned())
        }
    }
}

/// The camera: what it sees is in the file `scene`.
pub struct Scenes {
    pub scene: PathBuf,
    /// A file named like a video device, opened while pictures are taken, so
    /// that the desktop's camera mark sees it.
    pub device: Option<PathBuf>,
    /// The words `no-camera` and `webcam` in the file change the kind.
    pub pace: Duration,
    pub opened: AtomicUsize,
}

impl Scenes {
    pub fn new(scene: PathBuf) -> Self {
        Self { scene, device: None, pace: Duration::from_millis(33), opened: AtomicUsize::new(0) }
    }

    fn words(&self) -> String {
        std::fs::read_to_string(&self.scene).unwrap_or_default()
    }
}

struct Pictures {
    scene: PathBuf,
    pace: Duration,
    lit: bool,
    _device: Option<File>,
}

impl Stream for Pictures {
    fn next_frame(&mut self) -> io::Result<Frame> {
        std::thread::sleep(self.pace);
        let words = std::fs::read_to_string(&self.scene)?;
        if words.contains("unplugged") {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        self.lit = !self.lit;
        // A lamp that never goes off.
        let lit = self.lit || words.contains("steady");
        Ok(Scene::parse(&words).frame(lit))
    }
}

impl Cameras for Scenes {
    fn list(&self) -> Vec<Lens> {
        let words = self.words();
        let lens = |name: &str, id: &str| Lens {
            name: name.into(),
            id: id.into(),
            infrared: !id.is_empty(),
        };
        let mut all = Vec::new();
        if !words.contains("no-camera") {
            all.push(lens("Pretend camera", ""));
        }
        if !words.contains("no-camera") && !words.contains("webcam") {
            all.push(lens("Pretend camera", "stand-in camera"));
            if words.contains("second") {
                all.push(lens("Camera on the desk", "second camera"));
            }
        }
        all
    }

    fn open(&self, id: &str) -> io::Result<Box<dyn Stream>> {
        if !self.has(id) {
            return Err(io::ErrorKind::NotFound.into());
        }
        self.opened.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Pictures {
            scene: self.scene.clone(),
            pace: self.pace,
            lit: false,
            _device: self.device.as_ref().and_then(|d| File::open(d).ok()),
        }))
    }
}
