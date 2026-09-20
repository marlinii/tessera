//! Real OCR via [ocrs](https://github.com/robertknight/ocrs) — pure-Rust
//! text detection + recognition on the rten runtime, CPU-only, no system
//! dependencies. The production [`OcrReader`] for the deep-scan pass
//! (spec §6 Pass 2).
//!
//! Models (~20MB total) download on first use to `~/.cache/ocrs/` — the same
//! cache the `ocrs` CLI uses — and load from there ever after.

use std::io::Read;
use std::path::{Path, PathBuf};

use image::DynamicImage;
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use tessera_core::{Error, NewOcrRegion, Result};

use crate::ocr::OcrReader;

const DETECTION_URL: &str = "https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.rten";
const RECOGNITION_URL: &str =
    "https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.rten";

fn ocrs_error(e: impl std::fmt::Display) -> Error {
    Error::InvalidData(format!("ocrs: {e}"))
}

/// The directory model files are cached in (shared with the `ocrs` CLI).
fn cache_dir() -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| Error::Config("ocrs: HOME not set; cannot locate model cache".into()))?;
    Ok(home.join(".cache").join("ocrs"))
}

/// Return the local path of `url`'s model file, downloading it if absent.
fn ensure_model(url: &str) -> Result<PathBuf> {
    let dir = cache_dir()?;
    let name = url.rsplit('/').next().unwrap_or("model.rten");
    let path = dir.join(name);
    if path.exists() {
        return Ok(path);
    }
    std::fs::create_dir_all(&dir)?;
    let resp = ureq::get(url).call().map_err(ocrs_error)?;
    let mut bytes = Vec::new();
    resp.into_reader().read_to_end(&mut bytes)?;
    // Write via a temp file so a crash mid-download never leaves a truncated
    // model that poisons every later run.
    let tmp = dir.join(format!("{name}.partial"));
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

/// Text recognition over the bundled ocrs detection + recognition models.
pub struct OcrsReader {
    engine: OcrEngine,
}

impl std::fmt::Debug for OcrsReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OcrsReader").finish_non_exhaustive()
    }
}

impl OcrsReader {
    /// Load (downloading on first use) the detection and recognition models.
    pub fn load() -> Result<Self> {
        let detection = rten::Model::load_file(ensure_model(DETECTION_URL)?).map_err(ocrs_error)?;
        let recognition =
            rten::Model::load_file(ensure_model(RECOGNITION_URL)?).map_err(ocrs_error)?;
        let engine = OcrEngine::new(OcrEngineParams {
            detection_model: Some(detection),
            recognition_model: Some(recognition),
            ..Default::default()
        })
        .map_err(ocrs_error)?;
        Ok(Self { engine })
    }
}

impl OcrReader for OcrsReader {
    fn provider(&self) -> &str {
        "ocrs"
    }

    fn read_text(&self, _path: &Path, image: &DynamicImage) -> Result<Vec<NewOcrRegion>> {
        let rgb = image.to_rgb8();
        let source = ImageSource::from_bytes(rgb.as_raw(), rgb.dimensions()).map_err(ocrs_error)?;
        let input = self.engine.prepare_input(source).map_err(ocrs_error)?;
        let words = self.engine.detect_words(&input).map_err(ocrs_error)?;
        let lines = self.engine.find_text_lines(&input, &words);
        let texts = self
            .engine
            .recognize_text(&input, &lines)
            .map_err(ocrs_error)?;

        let mut out = Vec::new();
        for line in texts.into_iter().flatten() {
            let text = line.to_string();
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let rect = line.bounding_rect();
            let bbox = format!(
                "[{},{},{},{}]",
                rect.left() as i64,
                rect.top() as i64,
                rect.width() as i64,
                rect.height() as i64,
            );
            out.push(NewOcrRegion {
                text: trimmed.to_string(),
                bbox: Some(bbox),
                confidence: 1.0,
            });
        }
        Ok(out)
    }
}
