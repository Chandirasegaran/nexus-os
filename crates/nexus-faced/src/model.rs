//! The loader of the two models that `docs/face-unlock.md` recommends: YuNet
//! finds faces, SFace tells people apart. What goes in and comes out follows
//! OpenCV's `face_detect.cpp` and `face_recognize.cpp`.
//!
//! **Nothing here has run a real model.** No file of either is in the system,
//! and no library that runs ONNX files is built in, so [`load`] is given no
//! [`Runtime`] and face unlock stays hidden.

use crate::{Found, Frame, Model};
use std::{io, path::Path};

/// The files looked for.
pub const DETECTOR: &str = "face_detection_yunet_2023mar.onnx";
pub const RECOGNISER: &str = "face_recognition_sface_2021dec.onnx";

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

/// What runs ONNX files. There is none yet.
pub trait Runtime {
    fn open(&self, file: &Path) -> io::Result<Box<dyn Network>>;
}

/// The models in `folder`, when both are there and something can run them.
pub fn load(folder: &Path, runtime: Option<&dyn Runtime>) -> Option<Box<dyn Model>> {
    let runtime = runtime?;
    let open = |name: &str| {
        let file = folder.join(name);
        file.is_file().then(|| runtime.open(&file).ok()).flatten()
    };
    Some(Box::new(Onnx {
        detector: open(DETECTOR)?,
        recogniser: open(RECOGNISER)?,
    }))
}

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
/// Unchecked: from memory, OpenCV's cosine threshold for SFace on colour
/// pictures. Infrared pictures must be measured before release.
const THRESHOLD: f32 = 0.363;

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
        "yunet-2023mar sface-2021dec".into()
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
    use std::path::PathBuf;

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
        fn open(&self, file: &Path) -> io::Result<Box<dyn Network>> {
            Ok(Box::new(Fake(file.ends_with(DETECTOR))))
        }
    }

    fn folder(name: &str, files: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nx-face-model-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for f in files {
            std::fs::write(dir.join(f), b"not a model").unwrap();
        }
        dir
    }

    #[test]
    fn without_both_files_and_something_to_run_them_there_is_no_model() {
        let both = folder("both", &[DETECTOR, RECOGNISER]);
        let one = folder("one", &[DETECTOR]);
        assert!(load(&both, None).is_none());
        assert!(load(&one, Some(&Fakes)).is_none());
        assert!(load(Path::new("/nonexistent"), Some(&Fakes)).is_none());
        assert!(load(&both, Some(&Fakes)).is_some());
        assert!(crate::installed_model().is_none());
        for d in [both, one] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn a_face_is_read_where_the_network_says() {
        let dir = folder("read", &[DETECTOR, RECOGNISER]);
        let model = load(&dir, Some(&Fakes)).unwrap();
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
