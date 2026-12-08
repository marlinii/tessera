//! The real face pass (spec §6 Pass 2, Design Law 7 — **on by default**,
//! until the owner turns faces off): YuNet finds faces, SFace turns each into
//! an identity vector.
//!
//! Both come from the OpenCV model zoo and are licensed for any use — YuNet
//! (2023mar) under MIT, SFace (2021dec) under Apache-2.0 — which is why they
//! were chosen over the InsightFace models, whose weights are for
//! non-commercial use only. They run as ONNX on the pure-Rust rten runtime,
//! CPU-only, with no system libraries.
//!
//! The files (~39 MB) download on first use from the zoo, are checked against
//! pinned SHA-256 digests — a different file is refused, not used — and are
//! cached in `$XDG_CACHE_HOME/tessera/models` (or `~/.cache/…`).
//! `TESSERA_MODEL_DIR` points at a folder that already holds them, for a
//! machine that should never fetch anything.
//!
//! Nothing a detector sees leaves the machine: pixels in, boxes and vectors
//! out, into the local face layer that is never synced or shared.

use std::io::Read;
use std::path::{Path, PathBuf};

use image::{DynamicImage, GenericImageView, Rgb, RgbImage};
use rten::Model;
use rten_tensor::prelude::*;
use rten_tensor::NdTensor;
use sha2::{Digest, Sha256};
use tessera_core::{Error, NewFace, Result};

use crate::face::FaceDetector;
use crate::onnx_patch::modernize;

struct ModelFile {
    name: &'static str,
    url: &'static str,
    sha256: &'static str,
}

const YUNET: ModelFile = ModelFile {
    name: "face_detection_yunet_2023mar.onnx",
    url: "https://github.com/opencv/opencv_zoo/raw/main/models/face_detection_yunet/face_detection_yunet_2023mar.onnx",
    sha256: "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
};

const SFACE: ModelFile = ModelFile {
    name: "face_recognition_sface_2021dec.onnx",
    url: "https://github.com/opencv/opencv_zoo/raw/main/models/face_recognition_sface/face_recognition_sface_2021dec.onnx",
    sha256: "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
};

/// YuNet's fixed input: a 640×640 frame, the photo letterboxed into it.
const FRAME: usize = 640;
/// Detections below this are not faces (OpenCV's default is 0.9; a little
/// lower keeps turned and partly shaded faces).
const MIN_SCORE: f32 = 0.85;
/// Overlapping boxes above this IoU are the same face.
const NMS_IOU: f32 = 0.3;
/// Faces narrower than this many pixels in the photo are skipped: too few
/// pixels make a vector that matches everyone a little.
const MIN_FACE_PX: f32 = 36.0;
/// At most this many faces a photo — a crowd is not a set of people.
const MAX_FACES: usize = 40;
/// When a face joins a person. SFace's own pair threshold is 0.363, but it
/// was measured on strangers, and a family library is full of relatives:
/// on public-domain White House photos the highest scores between two
/// different people were 0.43 (mother and daughter) and 0.42 (sisters),
/// while one man across six photos scored 0.69–0.83 — and turned three
/// quarters away, 0.36–0.43. Set above the relatives, an angled shot may
/// start a second cluster of someone, which naming both alike settles;
/// set below them, a daughter is filed as her mother, which nothing
/// downstream can see.
const SAME_PERSON: f32 = 0.45;

/// The ArcFace-style five-point template SFace was trained on, in its
/// 112×112 crop: eyes, nose tip, mouth corners.
const TEMPLATE: [[f32; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];

fn model_error(e: impl std::fmt::Display) -> Error {
    Error::InvalidData(format!("faces: {e}"))
}

fn cache_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("TESSERA_MODEL_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let base = match std::env::var_os("XDG_CACHE_HOME") {
        Some(dir) => PathBuf::from(dir),
        None => std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(".cache"))
            .ok_or_else(|| {
                Error::Config("faces: HOME not set; cannot locate model cache".into())
            })?,
    };
    Ok(base.join("tessera").join("models"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The model's bytes: from the cache, or downloaded into it. Either way they
/// must match the pinned digest.
fn model_bytes(file: &ModelFile) -> Result<Vec<u8>> {
    let dir = cache_dir()?;
    let path = dir.join(file.name);
    if let Ok(bytes) = std::fs::read(&path) {
        if sha256_hex(&bytes) == file.sha256 {
            return Ok(bytes);
        }
        return Err(model_error(format!(
            "{} is not the expected file (SHA-256 mismatch); delete it to fetch it again",
            path.display()
        )));
    }
    std::fs::create_dir_all(&dir)?;
    let resp = ureq::get(file.url).call().map_err(model_error)?;
    let mut bytes = Vec::new();
    resp.into_reader().read_to_end(&mut bytes)?;
    if sha256_hex(&bytes) != file.sha256 {
        return Err(model_error(format!(
            "download of {} did not match its pinned SHA-256; refusing it",
            file.name
        )));
    }
    let tmp = dir.join(format!("{}.partial", file.name));
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, &path)?;
    Ok(bytes)
}

/// One face as YuNet reports it, in photo pixels.
#[derive(Clone, Debug)]
struct Detection {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    score: f32,
    landmarks: [[f32; 2]; 5],
}

fn iou(a: &Detection, b: &Detection) -> f32 {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    let inter = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    let union = a.w * a.h + b.w * b.h - inter;
    if union <= 0.0 {
        0.0
    } else {
        inter / union
    }
}

/// Greedy non-maximum suppression, best score first.
fn suppress(mut found: Vec<Detection>) -> Vec<Detection> {
    found.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Detection> = Vec::new();
    for d in found {
        if kept.iter().all(|k| iou(k, &d) < NMS_IOU) {
            kept.push(d);
        }
    }
    kept
}

/// The similarity transform (scale, rotation, shift) that best carries the
/// five landmarks onto the template, by least squares — returned as its
/// inverse, from crop pixels back to photo pixels, which is what sampling
/// needs: `photo = [a b; -b a] · (crop − crop_mean) + photo_mean`.
fn crop_to_photo(landmarks: &[[f32; 2]; 5]) -> ([f32; 2], [f32; 2], f32, f32) {
    let mean = |pts: &[[f32; 2]; 5]| {
        let (mut x, mut y) = (0.0, 0.0);
        for p in pts {
            x += p[0];
            y += p[1];
        }
        [x / 5.0, y / 5.0]
    };
    let ms = mean(landmarks);
    let md = mean(&TEMPLATE);
    let (mut dot, mut cross, mut norm) = (0.0f32, 0.0f32, 0.0f32);
    for (s, d) in landmarks.iter().zip(TEMPLATE.iter()) {
        let (px, py) = (s[0] - ms[0], s[1] - ms[1]);
        let (qx, qy) = (d[0] - md[0], d[1] - md[1]);
        dot += px * qx + py * qy;
        cross += px * qy - py * qx;
        norm += px * px + py * py;
    }
    // Forward: q = [a -b; b a] p, with a = dot/norm, b = cross/norm.
    let a = dot / norm.max(1e-6);
    let b = cross / norm.max(1e-6);
    let det = (a * a + b * b).max(1e-12);
    // Inverse of [a -b; b a] is [a b; -b a] / det.
    (md, ms, a / det, b / det)
}

fn sample(image: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 || x < -1.0 || y < -1.0 || x > w as f32 || y > h as f32 {
        return [0.0; 3];
    }
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    let px = |xi: f32, yi: f32| -> [f32; 3] {
        if xi < 0.0 || yi < 0.0 || xi >= w as f32 || yi >= h as f32 {
            return [0.0; 3];
        }
        let Rgb(p) = *image.get_pixel(xi as u32, yi as u32);
        [f32::from(p[0]), f32::from(p[1]), f32::from(p[2])]
    };
    let (a, b, c, d) = (
        px(x0, y0),
        px(x0 + 1.0, y0),
        px(x0, y0 + 1.0),
        px(x0 + 1.0, y0 + 1.0),
    );
    let mut out = [0.0; 3];
    for i in 0..3 {
        let top = a[i] * (1.0 - fx) + b[i] * fx;
        let bottom = c[i] * (1.0 - fx) + d[i] * fx;
        out[i] = top * (1.0 - fy) + bottom * fy;
    }
    out
}

/// YuNet + SFace, loaded once and reused for every photo.
pub struct YunetSfaceDetector {
    yunet: Model,
    sface: Model,
}

impl std::fmt::Debug for YunetSfaceDetector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("YunetSfaceDetector").finish_non_exhaustive()
    }
}

impl YunetSfaceDetector {
    /// Whether both models are already on this computer — on disk only.
    pub fn present() -> bool {
        let Ok(dir) = cache_dir() else {
            return false;
        };
        [&YUNET, &SFACE].iter().all(|m| dir.join(m.name).exists())
    }

    /// Load both models — downloading and verifying them on first use.
    pub fn load() -> Result<Self> {
        let yunet = Model::load(model_bytes(&YUNET)?).map_err(model_error)?;
        let sface_raw = model_bytes(&SFACE)?;
        let sface =
            modernize(&sface_raw).ok_or_else(|| model_error("SFace model could not be read"))?;
        let sface = Model::load(sface).map_err(model_error)?;
        Ok(Self { yunet, sface })
    }

    /// Find faces: letterbox into YuNet's frame, decode its three strides,
    /// suppress overlaps, and map back to photo pixels.
    fn find(&self, rgb: &RgbImage) -> Result<Vec<Detection>> {
        let (w, h) = rgb.dimensions();
        if w == 0 || h == 0 {
            return Ok(Vec::new());
        }
        let scale = FRAME as f32 / w.max(h) as f32;
        let (sw, sh) = (
            ((w as f32 * scale).round() as u32).clamp(1, FRAME as u32),
            ((h as f32 * scale).round() as u32).clamp(1, FRAME as u32),
        );
        let small = image::imageops::resize(rgb, sw, sh, image::imageops::FilterType::Triangle);
        // NCHW, BGR, raw 0–255 — what OpenCV's blobFromImage hands YuNet.
        let mut input = NdTensor::<f32, 4>::zeros([1, 3, FRAME, FRAME]);
        for (x, y, Rgb(p)) in small.enumerate_pixels() {
            let (x, y) = (x as usize, y as usize);
            input[[0, 0, y, x]] = f32::from(p[2]);
            input[[0, 1, y, x]] = f32::from(p[1]);
            input[[0, 2, y, x]] = f32::from(p[0]);
        }
        let id = |name: &str| self.yunet.node_id(name).map_err(model_error);
        let mut outputs = Vec::new();
        for stride in [8, 16, 32] {
            for head in ["cls", "obj", "bbox", "kps"] {
                outputs.push(id(&format!("{head}_{stride}"))?);
            }
        }
        let input_id = id("input")?;
        let values = self
            .yunet
            .run(vec![(input_id, input.into())], &outputs, None)
            .map_err(model_error)?;
        let mut tensors = Vec::with_capacity(values.len());
        for v in values {
            let t: NdTensor<f32, 3> = v.try_into().map_err(model_error)?;
            tensors.push(t);
        }

        let mut found = Vec::new();
        for (s, stride) in [8usize, 16, 32].into_iter().enumerate() {
            let [cls, obj, bbox, kps] = [
                &tensors[s * 4],
                &tensors[s * 4 + 1],
                &tensors[s * 4 + 2],
                &tensors[s * 4 + 3],
            ];
            let cols = FRAME / stride;
            let st = stride as f32;
            for i in 0..cls.size(1) {
                let c = cls[[0, i, 0]].clamp(0.0, 1.0);
                let o = obj[[0, i, 0]].clamp(0.0, 1.0);
                let score = (c * o).sqrt();
                if score < MIN_SCORE {
                    continue;
                }
                let (col, row) = ((i % cols) as f32, (i / cols) as f32);
                let cx = (col + bbox[[0, i, 0]]) * st;
                let cy = (row + bbox[[0, i, 1]]) * st;
                let bw = bbox[[0, i, 2]].exp() * st;
                let bh = bbox[[0, i, 3]].exp() * st;
                let mut landmarks = [[0.0f32; 2]; 5];
                for (k, l) in landmarks.iter_mut().enumerate() {
                    l[0] = (col + kps[[0, i, 2 * k]]) * st / scale;
                    l[1] = (row + kps[[0, i, 2 * k + 1]]) * st / scale;
                }
                found.push(Detection {
                    x: (cx - bw / 2.0) / scale,
                    y: (cy - bh / 2.0) / scale,
                    w: bw / scale,
                    h: bh / scale,
                    score,
                    landmarks,
                });
            }
        }
        let mut kept = suppress(found);
        kept.retain(|d| d.w >= MIN_FACE_PX && d.h >= MIN_FACE_PX);
        kept.truncate(MAX_FACES);
        Ok(kept)
    }

    /// A face's identity vector: align it onto SFace's template, then embed.
    fn embed(&self, rgb: &RgbImage, face: &Detection) -> Result<Vec<f32>> {
        let (md, ms, a, b) = crop_to_photo(&face.landmarks);
        // NCHW, RGB, raw 0–255 — FaceRecognizerSF swaps BGR to RGB itself.
        let mut input = NdTensor::<f32, 4>::zeros([1, 3, 112, 112]);
        for y in 0..112 {
            for x in 0..112 {
                let (qx, qy) = (x as f32 - md[0], y as f32 - md[1]);
                let px = a * qx + b * qy + ms[0];
                let py = -b * qx + a * qy + ms[1];
                let p = sample(rgb, px, py);
                for (c, v) in p.iter().enumerate() {
                    input[[0, c, y, x]] = *v;
                }
            }
        }
        let out = self
            .sface
            .run_one(input.into(), None)
            .map_err(model_error)?;
        let out: NdTensor<f32, 2> = out.try_into().map_err(model_error)?;
        let mut v = out.to_vec();
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
        for x in &mut v {
            *x /= norm;
        }
        Ok(v)
    }
}

impl FaceDetector for YunetSfaceDetector {
    fn provider(&self) -> &str {
        "yunet-2023mar+sface-2021dec"
    }

    fn pass_version(&self) -> i64 {
        2
    }

    fn same_person(&self) -> f32 {
        SAME_PERSON
    }

    fn detect(&self, _path: &Path, image: &DynamicImage) -> Result<Vec<NewFace>> {
        let (w, h) = image.dimensions();
        if w == 0 || h == 0 {
            return Ok(Vec::new());
        }
        let rgb = image.to_rgb8();
        let mut out = Vec::new();
        for face in self.find(&rgb)? {
            let embedding = self.embed(&rgb, &face)?;
            out.push(NewFace {
                bbox: format!(
                    "[{},{},{},{}]",
                    face.x.max(0.0).round(),
                    face.y.max(0.0).round(),
                    face.w.round(),
                    face.h.round()
                ),
                embedding,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_maps_onto_itself() {
        let (md, ms, a, b) = crop_to_photo(&TEMPLATE);
        assert!((a - 1.0).abs() < 1e-4 && b.abs() < 1e-4);
        assert!((md[0] - ms[0]).abs() < 1e-4);
    }

    #[test]
    fn a_face_twice_the_size_and_shifted_samples_back_to_it() {
        // Landmarks at 2× the template, moved by (100, 50): crop pixel
        // (56, 72) — the nose — lands on the photo's nose.
        let mut pts = TEMPLATE;
        for p in &mut pts {
            p[0] = p[0] * 2.0 + 100.0;
            p[1] = p[1] * 2.0 + 50.0;
        }
        let (md, ms, a, b) = crop_to_photo(&pts);
        let (qx, qy) = (TEMPLATE[2][0] - md[0], TEMPLATE[2][1] - md[1]);
        let px = a * qx + b * qy + ms[0];
        let py = -b * qx + a * qy + ms[1];
        assert!((px - pts[2][0]).abs() < 1e-2, "{px}");
        assert!((py - pts[2][1]).abs() < 1e-2, "{py}");
    }

    #[test]
    fn overlapping_boxes_keep_the_best() {
        let d = |x: f32, score: f32| Detection {
            x,
            y: 0.0,
            w: 100.0,
            h: 100.0,
            score,
            landmarks: [[0.0; 2]; 5],
        };
        let kept = suppress(vec![d(0.0, 0.9), d(10.0, 0.95), d(300.0, 0.88)]);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].score, 0.95);
    }
}
