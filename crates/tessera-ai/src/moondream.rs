//! A real VLM captioner — quantized Moondream 2 via pure-Rust `candle`.
//!
//! Moondream is the spec's CPU-capable floor for the VLM pass (§6 Pass 3): a
//! SigLIP-class vision encoder feeding a Phi-2 text decoder, here in q4_0 GGUF
//! quantization so every machine can run it. Enabled by the `moondream` feature;
//! weights + tokenizer are fetched from Hugging Face on first use (cached).

use std::path::Path;
use std::sync::Mutex;

use candle_core::{DType, Device, Tensor};
use candle_transformers::generation::LogitsProcessor;
use candle_transformers::models::moondream::Config;
use candle_transformers::models::quantized_moondream::Model;
use candle_transformers::quantized_var_builder::VarBuilder;
use image::DynamicImage;
use tokenizers::Tokenizer;

use tessera_core::{Error, Result};

use crate::caption::Captioner;

const MODEL_ID: &str = "moondream2-q4_0";
const PASS_VERSION: i64 = 1;
const HF_REPO: &str = "santiagomed/candle-moondream";
/// The revision these fingerprints are of, and the fingerprints (see
/// `fingerprint`): nothing changed upstream or on disk runs here.
#[allow(dead_code)]
const REVISION: &str = "79c9146a2371130ebf1d890ab7ed06d7dfff55be";
const WEIGHTS_SHA256: &str = "cdde43dcf5f4249111ad36cadd8810ea88bf3aabb33de2bab0146e50a31d78c0";
const TOKENIZER_SHA256: &str = "337da36be7a71a6e88aa9148967a7bc8736f4b47c7de8e19ba92b89e80734cfc";
const IMAGE_SIZE: u32 = 378;
const PROMPT: &str = "Describe this image in one sentence.";
const MAX_TOKENS: usize = 64;

fn vlm_err<E: std::fmt::Display>(e: E) -> Error {
    Error::InvalidData(format!("moondream: {e}"))
}

/// Quantized Moondream 2 image captioner (candle, CPU).
///
/// Generation mutates the decoder's KV cache, so the model sits behind a mutex;
/// captioning is single-file sequential anyway (it is the slow overnight pass).
pub struct MoondreamCaptioner {
    model: Mutex<Model>,
    tokenizer: Tokenizer,
    device: Device,
    /// `<|endoftext|>` — used both as the BOS marker and the stop token.
    special_token: u32,
}

impl std::fmt::Debug for MoondreamCaptioner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MoondreamCaptioner")
            .field("model", &MODEL_ID)
            .finish()
    }
}

impl MoondreamCaptioner {
    /// Download (cached) the quantized weights + tokenizer from Hugging Face.
    ///
    /// Each file checked against its fingerprint.
    /// Whether the model is already on this computer — on disk only.
    pub fn present() -> bool {
        let repo = hf_hub::Cache::from_env().model(HF_REPO.to_string());
        repo.get("model-q4_0.gguf").is_some() && repo.get("tokenizer.json").is_some()
    }

    pub fn load() -> Result<Self> {
        let api = hf_hub::api::sync::Api::new().map_err(vlm_err)?;
        // The cached copy when there is one — so a library starts offline —
        // and either way only the pinned files: a changed upstream file is
        // refused, never run.
        let repo = api.model(HF_REPO.to_string());
        let weights = repo.get("model-q4_0.gguf").map_err(vlm_err)?;
        crate::fingerprint::check(&weights, WEIGHTS_SHA256)?;
        let tokenizer = repo.get("tokenizer.json").map_err(vlm_err)?;
        crate::fingerprint::check(&tokenizer, TOKENIZER_SHA256)?;
        Self::from_files(&weights, &tokenizer)
    }

    /// Load from a local GGUF weights file + `tokenizer.json`.
    pub fn from_files(weights: &Path, tokenizer: &Path) -> Result<Self> {
        let device = Device::Cpu;
        let vb = VarBuilder::from_gguf(weights, &device).map_err(vlm_err)?;
        let model = Model::new(&Config::v2(), vb).map_err(vlm_err)?;
        let tokenizer = Tokenizer::from_file(tokenizer).map_err(vlm_err)?;
        let special_token = tokenizer
            .token_to_id("<|endoftext|>")
            .ok_or_else(|| vlm_err("tokenizer lacks <|endoftext|>"))?;
        Ok(Self {
            model: Mutex::new(model),
            tokenizer,
            device,
            special_token,
        })
    }

    /// Greedy-decode an answer to `PROMPT` conditioned on `image_embeds`.
    fn generate(&self, image_embeds: &Tensor) -> Result<String> {
        let prompt = format!("\n\nQuestion: {PROMPT}\n\nAnswer:");
        let encoding = self.tokenizer.encode(prompt, true).map_err(vlm_err)?;
        let mut tokens: Vec<u32> = encoding.get_ids().to_vec();
        let mut generated: Vec<u32> = Vec::new();

        let bos = Tensor::new(&[self.special_token], &self.device)
            .and_then(|t| t.unsqueeze(0))
            .map_err(vlm_err)?;
        // Temperature `None` = argmax: captions should be deterministic.
        let mut sampler = LogitsProcessor::new(0, None, None);

        let mut model = self.model.lock().unwrap_or_else(|e| e.into_inner());
        model.text_model.clear_kv_cache();
        for step in 0..MAX_TOKENS {
            // Step 0 feeds the whole prompt (+ image); later steps feed one token
            // and rely on the KV cache.
            let context = if step == 0 {
                &tokens[..]
            } else {
                &tokens[tokens.len() - 1..]
            };
            let input = Tensor::new(context, &self.device)
                .and_then(|t| t.unsqueeze(0))
                .map_err(vlm_err)?;
            let logits = if step == 0 {
                model
                    .text_model
                    .forward_with_img(&bos, &input, image_embeds)
            } else {
                model.text_model.forward(&input)
            }
            .map_err(vlm_err)?;
            let logits = logits
                .squeeze(0)
                .and_then(|l| l.to_dtype(DType::F32))
                .map_err(vlm_err)?;

            let next = sampler.sample(&logits).map_err(vlm_err)?;
            if next == self.special_token {
                break;
            }
            tokens.push(next);
            generated.push(next);
            // Moondream marks the end of an answer with a literal "<END>".
            if self
                .tokenizer
                .decode(&generated, true)
                .is_ok_and(|t| t.contains("<END>"))
            {
                break;
            }
        }

        let text = self.tokenizer.decode(&generated, true).map_err(vlm_err)?;
        let text = text.split("<END>").next().unwrap_or("").trim().to_string();
        if text.is_empty() {
            Err(vlm_err("empty caption"))
        } else {
            Ok(text)
        }
    }
}

/// Moondream preprocessing: resize to 378×378, scale to `[0,1]`, normalize with
/// mean/std 0.5; `[1,3,H,W]`.
fn image_to_tensor(image: &DynamicImage, device: &Device) -> candle_core::Result<Tensor> {
    let rgb = image
        .resize_exact(
            IMAGE_SIZE,
            IMAGE_SIZE,
            image::imageops::FilterType::Triangle,
        )
        .to_rgb8();
    let size = IMAGE_SIZE as usize;
    Tensor::from_vec(rgb.into_raw(), (size, size, 3), device)?
        .permute((2, 0, 1))?
        .to_dtype(DType::F32)?
        .affine(2.0 / 255.0, -1.0)? // (x/255 - 0.5) / 0.5
        .unsqueeze(0)
}

impl Captioner for MoondreamCaptioner {
    fn model_id(&self) -> &str {
        MODEL_ID
    }

    fn pass_version(&self) -> i64 {
        PASS_VERSION
    }

    fn caption(&self, image: &DynamicImage) -> Result<String> {
        let pixels = image_to_tensor(image, &self.device).map_err(vlm_err)?;
        let image_embeds = {
            let model = self.model.lock().unwrap_or_else(|e| e.into_inner());
            pixels.apply(model.vision_encoder()).map_err(vlm_err)?
        };
        self.generate(&image_embeds)
    }
}
