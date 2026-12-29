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
/// Where the whole picture shows no face at least this wide, in pixels of what
/// the detector was given, its middle half is looked at again, enlarged. A
/// small face is found more surely so, with no lower [`SCORE`].
const SURE: f32 = 96.0;
/// How much the middle is enlarged.
const ZOOM: f32 = 2.0;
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

/// A part of a picture: left, top, width and height, in its pixels.
type Part = (usize, usize, usize, usize);

/// `part` of the grey picture as three equal channels, at the top left of a
/// black square, and how many times it was enlarged: to fit the square, and at
/// most `zoom` times.
fn square(picture: &Frame, (left, top, width, height): Part, zoom: f32) -> (Tensor, f32) {
    let scale = (INPUT as f32 / width.max(height) as f32).min(zoom);
    let mut plane = vec![0.0; INPUT * INPUT];
    let at = |x: usize, y: usize| f32::from(picture.pixels[(top + y) * picture.width + left + x]);
    for y in 0..(height as f32 * scale) as usize {
        for x in 0..(width as f32 * scale) as usize {
            plane[y * INPUT + x] = if scale <= 1.0 {
                at((x as f32 / scale) as usize, (y as f32 / scale) as usize)
            } else {
                // Enlarged: between the four pixels around, not blocks of one.
                let from = |v: usize, size: usize| {
                    let v = ((v as f32 + 0.5) / scale - 0.5).clamp(0.0, (size - 1) as f32);
                    (v as usize, (v as usize + 1).min(size - 1), v.fract())
                };
                let ((x0, x1, fx), (y0, y1, fy)) = (from(x, width), from(y, height));
                let upper = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
                let lower = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
                upper * (1.0 - fy) + lower * fy
            };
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
    /// The faces of one part, where they are in the whole picture, and how much
    /// the part was enlarged.
    fn look(&self, picture: &Frame, part: Part, zoom: f32) -> (Vec<Face>, f32) {
        let (input, scale) = square(picture, part, zoom);
        let mut faces = self
            .detector
            .run(&input, &OUTPUTS)
            .map_or_else(Vec::new, |out| decode(&out, scale));
        let (left, top) = (part.0 as f32, part.1 as f32);
        for face in &mut faces {
            face.found.x += left;
            face.found.y += top;
            for point in &mut face.points {
                *point = (point.0 + left, point.1 + top);
            }
        }
        (faces, scale)
    }

    /// Every face of the whole picture, and those that only a second, enlarged
    /// look at the middle finds. The second look takes none away, so that it
    /// cannot hide somebody at the edge.
    fn faces(&self, picture: &Frame) -> Vec<Face> {
        let (width, height) = (picture.width, picture.height);
        if width < 2 || height < 2 || picture.pixels.len() != width * height {
            return Vec::new();
        }
        let (mut faces, scale) = self.look(picture, (0, 0, width, height), 1.0);
        if faces.iter().all(|f| f.found.width * scale < SURE) {
            let middle = (width / 4, height / 4, width / 2, height / 2);
            for face in self.look(picture, middle, ZOOM).0 {
                if faces.iter().all(|k| overlap(&k.found, &face.found) <= OVERLAP) {
                    faces.push(face);
                }
            }
        }
        faces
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
                                // 100 pixels square around the cell: large
                                // enough that the middle is not looked at.
                                "bbox" => &[0.0, 0.0, 2.525_728_6, 2.525_728_6],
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
        for (got, want) in [(f.x, 110.0), (f.y, 30.0), (f.width, 100.0), (f.height, 100.0), (f.yaw, 0.0)] {
            assert!((got - want).abs() < 0.01, "{got} {want}");
        }
        assert_eq!(model.embed(&picture, &f), Some(vec![0.6, 0.8]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A detector that finds each bright square it is given, when that is at
    /// least 40 pixels wide: as a real one, it misses what is small.
    struct Squares;

    impl Network for Squares {
        fn run(&self, input: &Tensor, names: &[&str]) -> Option<Vec<Tensor>> {
            let mut left = input.data[..INPUT * INPUT].to_vec();
            let mut squares = Vec::new();
            for start in 0..left.len() {
                if left[start] <= 200.0 {
                    continue;
                }
                let (mut x0, mut y0, mut x1, mut y1) = (INPUT, INPUT, 0, 0);
                let mut open = vec![start];
                left[start] = 0.0;
                while let Some(i) = open.pop() {
                    let (x, y) = (i % INPUT, i / INPUT);
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                    for next in [i.wrapping_sub(1), i + 1, i.wrapping_sub(INPUT), i + INPUT] {
                        if left.get(next).is_some_and(|v| *v > 200.0) {
                            left[next] = 0.0;
                            open.push(next);
                        }
                    }
                }
                if x1 - x0 >= 40 {
                    squares.push([x0, y0, x1, y1].map(|v| v as f32));
                }
            }
            let stride = 32;
            let side = INPUT / stride;
            let tensor = |name: &str| {
                let (kind, at) = name.split_once('_').unwrap();
                let cells = (INPUT / at.parse::<usize>().unwrap()).pow(2);
                let per = match kind {
                    "bbox" => 4,
                    "kps" => 10,
                    _ => 1,
                };
                let mut data = vec![0.0; cells * per];
                for [x0, y0, x1, y1] in squares.iter().filter(|_| at == "32") {
                    let step = stride as f32;
                    let (cx, cy) = ((x0 + x1) / 2.0 / step, (y0 + y1) / 2.0 / step);
                    let cell = cy as usize * side + cx as usize;
                    let values = match kind {
                        "bbox" => vec![cx.fract(), cy.fract(), ((x1 - x0) / step).ln(), ((y1 - y0) / step).ln()],
                        "kps" => [cx.fract(), cy.fract()].repeat(5),
                        _ => vec![1.0],
                    };
                    data[cell * per..][..per].copy_from_slice(&values);
                }
                Tensor { shape: vec![cells, per], data }
            };
            Some(names.iter().map(|n| tensor(n)).collect())
        }
    }

    /// 640x360 with a white square of each left, top and side.
    fn squares(all: &[(usize, usize, usize)]) -> Frame {
        let mut pixels = vec![20; 640 * 360];
        for &(left, top, side) in all {
            for y in top..top + side {
                pixels[y * 640 + left..][..side].fill(250);
            }
        }
        Frame { width: 640, height: 360, pixels }
    }

    fn places(model: &Onnx, picture: &Frame) -> Vec<[f32; 4]> {
        let mut all: Vec<[f32; 4]> = model
            .detect(picture)
            .iter()
            .map(|f| [f.x, f.y, f.width, f.height])
            .collect();
        all.sort_by(|a, b| a[0].total_cmp(&b[0]));
        all
    }

    fn near(got: &[[f32; 4]], want: &[(usize, usize, usize)]) {
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (g, &(left, top, side)) in got.iter().zip(want) {
            for (g, w) in g.iter().zip([left, top, side, side]) {
                assert!((g - w as f32).abs() <= 1.5, "{got:?} {want:?}");
            }
        }
    }

    #[test]
    fn a_small_face_in_the_middle_is_found_and_put_where_it_is() {
        let model = Onnx { detector: Box::new(Squares), recogniser: Box::new(Fake(false)) };
        // Too small for the first look, found by the second, mapped back.
        near(&places(&model, &squares(&[(300, 150, 30)])), &[(300, 150, 30)]);
        // The same outside the middle half is not found at all.
        near(&places(&model, &squares(&[(20, 20, 30)])), &[]);
        // One that both looks find is one face.
        near(&places(&model, &squares(&[(280, 140, 60)])), &[(280, 140, 60)]);
        // Somebody at the edge stays, however the middle is looked at.
        near(&places(&model, &squares(&[(10, 100, 60), (300, 150, 30)])), &[(10, 100, 60), (300, 150, 30)]);
        near(&places(&model, &squares(&[(300, 150, 30), (560, 100, 60)])), &[(300, 150, 30), (560, 100, 60)]);
        // Nothing: nothing is made up.
        near(&places(&model, &squares(&[])), &[]);
    }

    #[test]
    fn the_middle_is_enlarged_two_times_and_no_more() {
        let picture = squares(&[(300, 150, 30)]);
        let (input, scale) = square(&picture, (160, 90, 320, 180), ZOOM);
        assert_eq!(scale, 2.0);
        assert_eq!(input.data[((150 - 90) * 2 + 30) * INPUT + (300 - 160) * 2 + 30], 250.0);
        // A large picture is only made smaller, never larger than the square.
        let wide = Frame { width: 1280, height: 720, pixels: vec![0; 1280 * 720] };
        assert_eq!(square(&wide, (0, 0, 1280, 720), 1.0).1, 0.5);
        assert_eq!(square(&wide, (320, 180, 640, 360), ZOOM).1, 1.0);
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
