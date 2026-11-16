//! A real CLIP embedder (OpenAI ViT-B/32) implemented with pure-Rust `candle`.
//!
//! Enabled by the `clip` feature. Weights + tokenizer are fetched from Hugging
//! Face on first use (cached under the HF cache dir); inference runs on CPU.

use std::path::Path;

use candle_core::{DType, Device, Tensor, D};
use candle_nn::VarBuilder;
use candle_transformers::models::clip::{ClipConfig, ClipModel};
use image::DynamicImage;
use tokenizers::Tokenizer;

use tessera_core::{Error, Result};

use crate::embedder::Embedder;

const MODEL_ID: &str = "clip-vit-base-patch32";
const HF_REPO: &str = "openai/clip-vit-base-patch32";
/// The revision these fingerprints are of, and the fingerprints (see
/// `fingerprint`): nothing changed upstream or on disk runs here.
#[allow(dead_code)]
const REVISION: &str = "3d74acf9a28c67741b2f4f2ea7635f0aaf6f0268";
const WEIGHTS_SHA256: &str = "a63082132ba4f97a80bea76823f544493bffa8082296d62d71581a4feff1576f";
const TOKENIZER_SHA256: &str = "b556ac8c99757ffb677208af34bc8c6721572114111a6e0aaf5fa69ff0b8d842";
const IMAGE_SIZE: u32 = 224;
const EMBED_DIM: usize = 512;
const CONTEXT_LEN: usize = 77;

// CLIP image normalization constants (published values, stored as f32).
#[allow(clippy::excessive_precision)]
const MEAN: [f32; 3] = [0.481_454_66, 0.457_827_5, 0.408_210_73];
#[allow(clippy::excessive_precision)]
const STD: [f32; 3] = [0.268_629_54, 0.261_302_58, 0.275_777_1];

fn clip_err<E: std::fmt::Display>(e: E) -> Error {
    Error::InvalidData(format!("clip: {e}"))
}

/// OpenAI CLIP ViT-B/32 image + text embedder (candle, CPU).
pub struct ClipEmbedder {
    model: ClipModel,
    tokenizer: Tokenizer,
    device: Device,
}

impl std::fmt::Debug for ClipEmbedder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipEmbedder")
            .field("model", &MODEL_ID)
            .finish()
    }
}

impl ClipEmbedder {
    /// Whether the model is already on this computer — looked for on disk
    /// only, never fetched.
    pub fn present() -> bool {
        let repo = hf_hub::Cache::from_env().model(HF_REPO.to_string());
        repo.get("pytorch_model.bin").is_some() && repo.get("tokenizer.json").is_some()
    }

    /// Download (cached) the weights + tokenizer from Hugging Face — each
    /// file checked against its fingerprint — and load them.
    pub fn load() -> Result<Self> {
        let api = hf_hub::api::sync::Api::new().map_err(clip_err)?;
        // The cached copy when there is one — so a library starts offline —
        // and either way only the pinned files: a changed upstream file is
        // refused, never run.
        let repo = api.model(HF_REPO.to_string());
        let weights = repo.get("pytorch_model.bin").map_err(clip_err)?;
        crate::fingerprint::check(&weights, WEIGHTS_SHA256)?;
        let tokenizer = repo.get("tokenizer.json").map_err(clip_err)?;
        crate::fingerprint::check(&tokenizer, TOKENIZER_SHA256)?;
        Self::from_files(&weights, &tokenizer)
    }

    /// Load from local weights (`.safetensors` or PyTorch `.bin`) + `tokenizer.json`.
    pub fn from_files(weights: &Path, tokenizer: &Path) -> Result<Self> {
        let device = Device::Cpu;
        let is_safetensors = weights.extension().and_then(|e| e.to_str()) == Some("safetensors");
        let vb = if is_safetensors {
            let tensors = candle_core::safetensors::load(weights, &device).map_err(clip_err)?;
            VarBuilder::from_tensors(tensors, DType::F32, &device)
        } else {
            VarBuilder::from_pth(weights, DType::F32, &device).map_err(clip_err)?
        };
        let model = ClipModel::new(vb, &ClipConfig::vit_base_patch32()).map_err(clip_err)?;
        let tokenizer = Tokenizer::from_file(tokenizer).map_err(clip_err)?;
        Ok(Self {
            model,
            tokenizer,
            device,
        })
    }
}

/// CLIP preprocessing: resize to 224×224, scale to `[0,1]`, normalize; `[1,3,H,W]`.
fn image_to_tensor(image: &DynamicImage, device: &Device) -> candle_core::Result<Tensor> {
    let rgb = image
        .resize_exact(
            IMAGE_SIZE,
            IMAGE_SIZE,
            image::imageops::FilterType::Triangle,
        )
        .to_rgb8();
    let size = IMAGE_SIZE as usize;
    let pixels = Tensor::from_vec(rgb.into_raw(), (size, size, 3), device)?
        .permute((2, 0, 1))?
        .to_dtype(DType::F32)?
        .affine(1.0 / 255.0, 0.0)?;
    let mean = Tensor::new(&MEAN, device)?.reshape((3, 1, 1))?;
    let std = Tensor::new(&STD, device)?.reshape((3, 1, 1))?;
    pixels
        .broadcast_sub(&mean)?
        .broadcast_div(&std)?
        .unsqueeze(0)
}

/// L2-normalize a `[1, dim]` feature tensor and return its row as a `Vec<f32>`.
fn normalize_row(feat: &Tensor) -> candle_core::Result<Vec<f32>> {
    let norm = feat.sqr()?.sum_keepdim(D::Minus1)?.sqrt()?;
    feat.broadcast_div(&norm)?.squeeze(0)?.to_vec1::<f32>()
}

impl Embedder for ClipEmbedder {
    fn model_id(&self) -> &str {
        MODEL_ID
    }

    fn dim(&self) -> usize {
        EMBED_DIM
    }

    fn embed_image(&self, image: &DynamicImage) -> Result<Vec<f32>> {
        let pixels = image_to_tensor(image, &self.device).map_err(clip_err)?;
        let feat = self.model.get_image_features(&pixels).map_err(clip_err)?;
        normalize_row(&feat).map_err(clip_err)
    }

    fn embed_text(&self, text: &str) -> Result<Vec<f32>> {
        let encoding = self.tokenizer.encode(text, true).map_err(clip_err)?;
        let mut ids: Vec<u32> = encoding.get_ids().to_vec();
        ids.truncate(CONTEXT_LEN);
        let input = Tensor::new(ids.as_slice(), &self.device)
            .and_then(|t| t.unsqueeze(0))
            .map_err(clip_err)?;
        let feat = self.model.get_text_features(&input).map_err(clip_err)?;
        normalize_row(&feat).map_err(clip_err)
    }
}
