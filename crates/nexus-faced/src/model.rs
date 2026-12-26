//! The loader of the two models that `docs/face-unlock.md` recommends: YuNet
//! finds faces, SFace tells people apart. What goes in and comes out follows
//! OpenCV's `face_detect.cpp` and `face_recognize.cpp`.
//!
//! The files are used only when they are exactly the published ones and only
//! root could have put them there. They are loaded for a look and freed after
//! it. A build without them shows no face unlock.

use crate::{Found, Frame, Installed, Model, Models};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tract_onnx::prelude::*;

/// Where the package puts them.
pub const FOLDER: &str = "/usr/share/nexus/face";

/// A model file as OpenCV Zoo publishes it.
#[derive(Debug, Clone, Copy)]
pub struct Known {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

pub const DETECTOR: Known = Known {
    name: "face_detection_yunet_2023mar.onnx",
    size: 232_589,
    sha256: "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
};
pub const RECOGNISER: Known = Known {
    name: "face_recognition_sface_2021dec.onnx",
    size: 38_696_353,
    sha256: "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
};

/// A network's input or output: numbers in rows, with their shape.
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

/// One loaded network. The outputs come in the order of `names`.
pub trait Network: Send + Sync {
    fn run(&self, input: &Tensor, names: &[&str]) -> Option<Vec<Tensor>>;
}

/// What runs ONNX files. `input` is the shape the network will be given.
pub trait Runtime: Send + Sync {
    fn open(&self, onnx: &[u8], input: &[usize]) -> io::Result<Box<dyn Network>>;
}

/// `tract`: plain Rust, on the processor.
pub struct Tract;

struct Plan {
    plan: std::sync::Arc<TypedRunnableModel>,
    outputs: Vec<String>,
}

fn broken(e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

impl Runtime for Tract {
    fn open(&self, onnx: &[u8], input: &[usize]) -> io::Result<Box<dyn Network>> {
        let model = tract_onnx::onnx()
            .model_for_read(&mut &onnx[..])
            .and_then(|m| m.with_input_fact(0, f32::fact(input).into()))
            .and_then(|m| m.into_optimized())
            .map_err(broken)?;
        let outputs = model
            .output_outlets()
            .map_err(broken)?
            .iter()
            .map(|o| model.outlet_label(*o).unwrap_or_default().to_owned())
            .collect();
        let plan = model.into_runnable().map_err(broken)?;
        Ok(Box::new(Plan { plan, outputs }))
    }
}

impl Network for Plan {
    fn run(&self, input: &Tensor, names: &[&str]) -> Option<Vec<Tensor>> {
        let value = tract_onnx::prelude::Tensor::from_shape(&input.shape, &input.data).ok()?;
        let said = self.plan.run(tvec!(value.into())).ok()?;
        let take = |v: &TValue| {
            let data = v.to_plain_array_view::<f32>().ok()?.iter().copied().collect();
            Some(Tensor { shape: v.shape().to_vec(), data })
        };
        if names.is_empty() {
            return said.iter().map(take).collect();
        }
        names
            .iter()
            .map(|name| take(said.get(self.outputs.iter().position(|o| o == name)?)?))
            .collect()
    }
}

/// The bytes of `known` in `folder`, only when they are the published ones and
/// only the account `owner` (root) could have written them. The error is plain
/// words and names the file.
fn trusted(folder: &Path, known: &Known, owner: u32) -> Result<Vec<u8>, String> {
    let file = folder.join(known.name);
    let wrong = |why: &str| format!("{} {why}", known.name);
    let guarded = |m: &fs::Metadata| m.uid() == owner && m.mode() & 0o022 == 0;
    let around = fs::symlink_metadata(folder).map_err(|_| wrong("is missing"))?;
    let meta = fs::symlink_metadata(&file).map_err(|_| wrong("is missing"))?;
    if !around.is_dir() || !meta.is_file() {
        return Err(wrong("is not an ordinary file"));
    }
    if !guarded(&around) || !guarded(&meta) {
        return Err(wrong("could be changed by others than root"));
    }
    if meta.len() != known.size {
        return Err(wrong("has the wrong size"));
    }
    let bytes = fs::read(&file).map_err(|_| wrong("cannot be read"))?;
    let sum: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if bytes.len() as u64 != known.size || sum != known.sha256 {
        return Err(wrong("is not the published file (its checksum differs)"));
    }
    Ok(bytes)
}

/// What tells that a file is still the one that was checked.
type Stamp = [Option<(u64, u64, u64, i64, i64, i64, i64, u32, u32)>; 3];

/// The models of a folder.
pub struct Folder {
    pub folder: PathBuf,
    pub owner: u32,
    pub files: [Known; 2],
    pub runtime: Box<dyn Runtime>,
    /// The last check, so that a question does not read 39 MB again.
    checked: Mutex<Option<(Stamp, Installed)>>,
}

impl Folder {
    pub fn new(folder: PathBuf, owner: u32, files: [Known; 2], runtime: Box<dyn Runtime>) -> Self {
        Self { folder, owner, files, runtime, checked: Mutex::new(None) }
    }

    fn stamp(&self) -> Stamp {
        let of = |path: PathBuf| {
            fs::symlink_metadata(path).ok().map(|m| {
                let times = (m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec());
                (m.dev(), m.ino(), m.len(), times.0, times.1, times.2, times.3, m.uid(), m.mode())
            })
        };
        [
            of(self.folder.clone()),
            of(self.folder.join(self.files[0].name)),
            of(self.folder.join(self.files[1].name)),
        ]
    }

    fn bytes(&self) -> Result<[Vec<u8>; 2], String> {
        let [a, b] = &self.files;
        Ok([trusted(&self.folder, a, self.owner)?, trusted(&self.folder, b, self.owner)?])
    }
}

impl Models for Folder {
    fn installed(&self) -> Installed {
        let stamp = self.stamp();
        // Neither file: a build without them, and nothing to say.
        if stamp[1].is_none() && stamp[2].is_none() {
            return Installed::No;
        }
        let mut checked = self.checked.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, was)) = checked.as_ref().filter(|c| c.0 == stamp) {
            return was.clone();
        }
        let now = match self.bytes() {
            Ok(_) => Installed::Yes(ID.into()),
            Err(why) => {
                eprintln!("nexus-faced: face unlock is off: {why}");
                Installed::Damaged
            }
        };
        *checked = Some((stamp, now.clone()));
        now
    }

    fn load(&self) -> Result<Box<dyn Model>, String> {
        // Checked again: what is run is what was just read and summed.
        let [detector, recogniser] = self.bytes()?;
        let open = |bytes: &[u8], side: usize, name: &str| {
            self.runtime
                .open(bytes, &[1, 3, side, side])
                .map_err(|e| format!("{name} cannot be run: {e}"))
        };
        Ok(Box::new(Onnx {
            detector: open(&detector, INPUT, self.files[0].name)?,
            recogniser: open(&recogniser, ALIGNED, self.files[1].name)?,
        }))
    }
}

/// Kept with the face data.
const ID: &str = "yunet-2023mar sface-2021dec";

/// Side of the detector's square input.
const INPUT: usize = 640;
const STRIDES: [usize; 3] = [8, 16, 32];
const OUTPUTS: [&str; 12] = [
    "cls_8", "cls_16", "cls_32", "obj_8", "obj_16", "obj_32", "bbox_8", "bbox_16", "bbox_32",
    "kps_8", "kps_16", "kps_32",
];
/// Below this a face is not one; boxes that overlap more than this are one.
/// Unchecked: from memory of OpenCV's examples, and not tried on any picture.
const SCORE: f32 = 0.9;
const OVERLAP: f32 = 0.3;
/// SFace's aligned picture, and where its five points belong in it: right eye,
/// left eye, nose, right and left corner of the mouth.
const ALIGNED: usize = 112;
const PLACES: [(f32, f32); 5] = [
    (38.2946, 51.6963),
    (73.5318, 51.5014),
    (56.0252, 71.7366),
    (41.5493, 92.3655),
    (70.7299, 92.2041),
];
/// Stricter than the 0.363 OpenCV gives for two colour pictures: here a face is
/// held against up to forty stored looks, and each is another chance for a
/// stranger. Someone not known types the password. Infrared pictures are not
/// measured yet.
const THRESHOLD: f32 = 0.5;

#[derive(Debug, Clone, Copy)]
struct Face {
    score: f32,
    found: Found,
    points: [(f32, f32); 5],
}

struct Onnx {
    detector: Box<dyn Network>,
    recogniser: Box<dyn Network>,
}

/// The grey picture as three equal channels, on a black square.
fn square(picture: &Frame) -> (Tensor, f32) {
    let scale = (INPUT as f32 / picture.width.max(picture.height) as f32).min(1.0);
    let mut plane = vec![0.0; INPUT * INPUT];
    let (width, height) = (
        (picture.width as f32 * scale) as usize,
        (picture.height as f32 * scale) as usize,
    );
    for y in 0..height {
        for x in 0..width {
            let from = (y as f32 / scale) as usize * picture.width + (x as f32 / scale) as usize;
            plane[y * INPUT + x] = f32::from(picture.pixels[from]);
        }
    }
    let data = plane.repeat(3);
    (Tensor { shape: vec![1, 3, INPUT, INPUT], data }, scale)
}

/// How far the head is turned, guessed from where the nose sits between the
/// eyes. Positive to the person's left: in an unmirrored picture the nose then
/// moves to the right. A rough guess that needs a real camera.
fn yaw(points: &[(f32, f32); 5]) -> f32 {
    let [right_eye, left_eye, nose, ..] = *points;
    let apart = (left_eye.0 - right_eye.0).abs().max(1.0);
    let off = (nose.0 - (left_eye.0 + right_eye.0) / 2.0) / apart;
    off.clamp(-1.0, 1.0).asin().to_degrees()
}

/// How much of the two boxes is shared, from 0 to 1.
fn overlap(a: &Found, b: &Found) -> f32 {
    let along = |a: f32, al: f32, b: f32, bl: f32| ((a + al).min(b + bl) - a.max(b)).max(0.0);
    let both = along(a.x, a.width, b.x, b.width) * along(a.y, a.height, b.y, b.height);
    both / (a.width * a.height + b.width * b.height - both).max(1.0)
}

/// The faces in the detector's twelve outputs, the surest first. Outputs of the
/// wrong size give none.
fn decode(outputs: &[Tensor], scale: f32) -> Vec<Face> {
    let mut faces = Vec::new();
    if outputs.len() != OUTPUTS.len() {
        return faces;
    }
    for (i, stride) in STRIDES.into_iter().enumerate() {
        let side = INPUT / stride;
        let cells = side * side;
        let [cls, obj, boxes, points] = [0, 3, 6, 9].map(|at| &outputs[at + i].data);
        if cls.len() != cells || obj.len() != cells || boxes.len() != cells * 4 || points.len() != cells * 10
        {
            return Vec::new();
        }
        let step = stride as f32 / scale;
        for cell in 0..cells {
            let score = (cls[cell].clamp(0.0, 1.0) * obj[cell].clamp(0.0, 1.0)).sqrt();
            if score.is_nan() || score < SCORE {
                continue;
            }
            let (column, row) = ((cell % side) as f32, (cell / side) as f32);
            let b = &boxes[cell * 4..][..4];
            let (width, height) = (b[2].exp() * step, b[3].exp() * step);
            let mut found = Found {
                x: (column + b[0]) * step - width / 2.0,
                y: (row + b[1]) * step - height / 2.0,
                width,
                height,
                yaw: 0.0,
            };
            if ![found.x, found.y, width, height].iter().all(|v| v.is_finite()) {
                continue;
            }
            let p = &points[cell * 10..][..10];
            let points = std::array::from_fn(|n| {
                ((p[2 * n] + column) * step, (p[2 * n + 1] + row) * step)
            });
            found.yaw = yaw(&points);
            faces.push(Face { score, found, points });
        }
    }
    faces.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Face> = Vec::new();
    for face in faces {
        if kept.iter().all(|k| overlap(&k.found, &face.found) <= OVERLAP) {
            kept.push(face);
        }
    }
    kept
}

/// The face turned and sized so that its five points fall on [`PLACES`]: the
/// best fit of a turn, one scale and a shift.
fn align(picture: &Frame, points: &[(f32, f32); 5]) -> Option<Tensor> {
    let mean = |p: &[(f32, f32); 5]| {
        let (x, y) = p.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
        (x / 5.0, y / 5.0)
    };
    let (from, to) = (mean(&PLACES), mean(points));
    // From the aligned picture back into the camera's, as a complex number.
    let (mut re, mut im, mut length) = (0.0, 0.0, 0.0);
    for (p, q) in PLACES.iter().zip(points) {
        let (px, py, qx, qy) = (p.0 - from.0, p.1 - from.1, q.0 - to.0, q.1 - to.1);
        re += px * qx + py * qy;
        im += px * qy - py * qx;
        length += px * px + py * py;
    }
    let (re, im) = (re / length, im / length);
    let size = re * re + im * im;
    if size.is_nan() || size <= 1e-4 {
        return None;
    }
    let at = |x: usize, y: usize| f32::from(picture.pixels[y * picture.width + x]);
    let mut plane = Vec::with_capacity(ALIGNED * ALIGNED);
    for y in 0..ALIGNED {
        for x in 0..ALIGNED {
            let (dx, dy) = (x as f32 - from.0, y as f32 - from.1);
            let (sx, sy) = (re * dx - im * dy + to.0, im * dx + re * dy + to.1);
            let inside = sx >= 0.0
                && sy >= 0.0
                && sx < (picture.width - 1) as f32
                && sy < (picture.height - 1) as f32;
            plane.push(if inside {
                let (left, top) = (sx as usize, sy as usize);
                let (fx, fy) = (sx - left as f32, sy - top as f32);
                let upper = at(left, top) * (1.0 - fx) + at(left + 1, top) * fx;
                let lower = at(left, top + 1) * (1.0 - fx) + at(left + 1, top + 1) * fx;
                upper * (1.0 - fy) + lower * fy
            } else {
                0.0
            });
        }
    }
    Some(Tensor { shape: vec![1, 3, ALIGNED, ALIGNED], data: plane.repeat(3) })
}

impl Onnx {
    fn faces(&self, picture: &Frame) -> Vec<Face> {
        if picture.width == 0 || picture.pixels.len() != picture.width * picture.height {
            return Vec::new();
        }
        let (input, scale) = square(picture);
        self.detector
            .run(&input, &OUTPUTS)
            .map_or_else(Vec::new, |out| decode(&out, scale))
    }
}

impl Model for Onnx {
    fn id(&self) -> String {
        ID.into()
    }

    fn detect(&self, picture: &Frame) -> Vec<Found> {
        self.faces(picture).into_iter().map(|f| f.found).collect()
    }

    fn embed(&self, picture: &Frame, face: &Found) -> Option<Vec<f32>> {
        // The points of this face, found again.
        let found = self.faces(picture).into_iter().find(|f| overlap(&f.found, face) > 0.5)?;
        let input = align(picture, &found.points)?;
        // The exported model has one output.
        let out = self.recogniser.run(&input, &[])?.pop()?.data;
        let length = out.iter().map(|x| x * x).sum::<f32>().sqrt();
        (length.is_finite() && length > 1e-6).then(|| out.iter().map(|x| x / length).collect())
    }

    fn threshold(&self) -> f32 {
        THRESHOLD
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Says there is one face, in the cell at column 20, row 10 of stride 8.
    struct Fake(bool);

    impl Network for Fake {
        fn run(&self, input: &Tensor, names: &[&str]) -> Option<Vec<Tensor>> {
            assert_eq!(input.data.len(), input.shape.iter().product::<usize>());
            if !self.0 {
                return Some(vec![Tensor { shape: vec![1, 2], data: vec![3.0, 4.0] }]);
            }
            Some(
                names
                    .iter()
                    .map(|name| {
                        let (kind, stride) = name.split_once('_').unwrap();
                        let side = INPUT / stride.parse::<usize>().unwrap();
                        let per = match kind {
                            "bbox" => 4,
                            "kps" => 10,
                            _ => 1,
                        };
                        let mut data = vec![0.0; side * side * per];
                        if stride == "8" {
                            let cell = 10 * side + 20;
                            let values: &[f32] = match kind {
                                // 80 pixels square around the cell.
                                "bbox" => &[0.0, 0.0, std::f32::consts::LN_10, std::f32::consts::LN_10],
                                "kps" => &[-2., -1., 2., -1., 0., 0., -1.5, 2., 1.5, 2.],
                                _ => &[1.0],
                            };
                            data[cell * per..][..per].copy_from_slice(values);
                        }
                        Tensor { shape: vec![side * side, per], data }
                    })
                    .collect(),
            )
        }
    }

    struct Fakes;

    impl Runtime for Fakes {
        fn open(&self, _: &[u8], input: &[usize]) -> io::Result<Box<dyn Network>> {
            Ok(Box::new(Fake(input[2] == INPUT)))
        }
    }

    // The sums of "detector" and of "recogniser".
    const SMALL: [Known; 2] = [
        Known {
            name: "d.onnx",
            size: 8,
            sha256: "f2b3cbe41413047352141e5b863d87e696ec4f52b503040dba3a5700acd529a0",
        },
        Known {
            name: "r.onnx",
            size: 10,
            sha256: "58ce079bfa5eae7086390db8a4a3069c469d25b48ae8d3f4dd6ecc37f04fff60",
        },
    ];

    fn folder(name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nx-face-model-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("d.onnx"), b"detector").unwrap();
        fs::write(dir.join("r.onnx"), b"recogniser").unwrap();
        for p in [dir.clone(), dir.join("d.onnx"), dir.join("r.onnx")] {
            let mode = if p.is_dir() { 0o755 } else { 0o644 };
            fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
        }
        dir
    }

    fn me() -> u32 {
        // SAFETY: always succeeds.
        unsafe { libc::getuid() }
    }

    fn models(dir: &Path, owner: u32) -> Folder {
        Folder::new(dir.to_owned(), owner, SMALL, Box::new(Fakes))
    }

    fn refused(dir: &Path, owner: u32, words: &str) {
        let m = models(dir, owner);
        assert_eq!(m.installed(), Installed::Damaged, "{words}");
        let why = m.load().err().expect(words);
        assert!(why.contains(words), "{why}");
    }

    #[test]
    fn only_the_published_files_that_root_alone_can_change_are_used() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = folder("trust");
        let (d, r) = (dir.join("d.onnx"), dir.join("r.onnx"));
        let good = models(&dir, me());
        assert_eq!(good.installed(), Installed::Yes(ID.into()));
        assert!(good.load().is_ok());
        // Changed, same size. The earlier check is not remembered.
        fs::write(&d, b"detectoR").unwrap();
        assert_eq!(good.installed(), Installed::Damaged);
        refused(&dir, me(), "d.onnx is not the published file");
        // Cut short.
        fs::write(&d, b"detec").unwrap();
        refused(&dir, me(), "d.onnx has the wrong size");
        // One of the two missing.
        fs::remove_file(&d).unwrap();
        refused(&dir, me(), "d.onnx is missing");
        // A link to a good file is not one.
        fs::write(dir.join("elsewhere"), b"detector").unwrap();
        symlink(dir.join("elsewhere"), &d).unwrap();
        refused(&dir, me(), "d.onnx is not an ordinary file");
        fs::remove_file(&d).unwrap();
        fs::write(&d, b"detector").unwrap();
        // Writable by others, the file or its folder.
        fs::set_permissions(&r, fs::Permissions::from_mode(0o666)).unwrap();
        refused(&dir, me(), "r.onnx could be changed by others than root");
        fs::set_permissions(&r, fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        refused(&dir, me(), "could be changed by others than root");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        // Somebody else's: what root's check says of files that are not root's.
        refused(&dir, me() + 1, "d.onnx could be changed by others than root");
        // Neither file: a build without them says nothing.
        fs::remove_file(&d).unwrap();
        fs::remove_file(&r).unwrap();
        assert_eq!(models(&dir, me()).installed(), Installed::No);
        assert_eq!(models(Path::new("/nonexistent"), 0).installed(), Installed::No);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_build_script_takes_the_same_files() {
        let script = include_str!("../../../tools/models/face.sh");
        for k in [super::DETECTOR, super::RECOGNISER] {
            let line = format!("{} {} {}", k.name, k.size, k.sha256);
            assert!(script.contains(&line), "{line}");
        }
    }

    #[test]
    fn a_face_is_read_where_the_network_says() {
        let dir = folder("read");
        let model = models(&dir, me()).load().unwrap();
        let picture = Frame { width: 320, height: 240, pixels: vec![100; 320 * 240] };
        let faces = model.detect(&picture);
        assert_eq!(faces.len(), 1);
        let f = faces[0];
        for (got, want) in [(f.x, 120.0), (f.y, 40.0), (f.width, 80.0), (f.height, 80.0), (f.yaw, 0.0)] {
            assert!((got - want).abs() < 0.01, "{got} {want}");
        }
        assert_eq!(model.embed(&picture, &f), Some(vec![0.6, 0.8]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_turned_head_and_rubbish_from_the_network() {
        let straight = [(10.0, 10.0), (30.0, 10.0), (20.0, 20.0), (12.0, 30.0), (28.0, 30.0)];
        let mut left = straight;
        left[2].0 = 26.0;
        assert_eq!(yaw(&straight), 0.0);
        assert!(yaw(&left) > 8.0);
        assert!(decode(&[], 1.0).is_empty());
        let empty = Tensor { shape: vec![0], data: Vec::new() };
        assert!(decode(&vec![empty; 12], 1.0).is_empty());
        // All five points in one place cannot be aligned.
        let picture = Frame { width: 64, height: 64, pixels: vec![0; 64 * 64] };
        assert!(align(&picture, &[(5.0, 5.0); 5]).is_none());
    }
}
