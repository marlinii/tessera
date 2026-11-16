//! A generative Studio provider: Stable Diffusion 1.5, image-to-image, on
//! pure-Rust `candle` (CPU). Enabled by the `studio` feature.
//!
//! What it does is redraw a photo in a painted style: the photo is taken
//! down to the model's size, partly dissolved into noise, and drawn back
//! under a description of the style. How much is dissolved decides how much
//! is the photo and how much is the model — and **any** of it being the
//! model is what matters here: everything this returns is `generated`
//! (Design Law 8), and is labelled so for good by everything downstream.
//!
//! Restoring and expanding are not this model's work — it invents, where
//! restoring must not — so those, and the plain styles, are handed to
//! [`PixelStudio`], whose results stay *edited*.
//!
//! Weights (~2.1 GB, half-precision) come from Hugging Face on first use
//! and are cached. Minutes an image on a CPU: this is for a picture someone
//! asked for, never a pass over the library.

use std::sync::Mutex;

use candle_core::{DType, Device, IndexOp, Module, Tensor};
use candle_transformers::models::stable_diffusion::{
    self as sd, clip::ClipTextTransformer, unet_2d::UNet2DConditionModel, vae::AutoEncoderKL,
    StableDiffusionConfig,
};
use image::{imageops, DynamicImage, RgbImage};
use tokenizers::Tokenizer;

use tessera_core::{Error, Result};

use crate::studio::{Made, PixelStudio, Studio, StudioOp, Style};

const MODEL_ID: &str = "stable-diffusion-v1-5";
const HF_REPO: &str = "stable-diffusion-v1-5/stable-diffusion-v1-5";
const TOKENIZER_REPO: &str = "openai/clip-vit-base-patch32";
/// The revision the fingerprints below are of.
#[allow(dead_code)]
const REVISION: &str = "451f4fe16113bff5a5d2269ed5ad43b0592e9a14";
/// The model draws at this size on its long side; more is not better for
/// it, only slower.
const LONG_SIDE: u32 = 512;
/// Steps of a full drawing; a redraw does the last [`STRENGTH`] of them.
const STEPS: usize = 24;
/// How far towards noise the photo is taken: enough to change how it is
/// drawn, and as little as that takes. Measured on a photo of two utility
/// poles: at 0.55 the second pole came back as tree trunks and the wires
/// were gone; lower keeps more of what was there. It still invents.
const STRENGTH: f64 = 0.45;
/// How firmly the description is followed.
const GUIDANCE: f64 = 7.5;
/// Stable Diffusion's latent scale.
const VAE_SCALE: f64 = 0.18215;
const CONTEXT: usize = 77;

/// The painted styles: a name, what it looks like, and what the model is
/// told. The words to the model are fixed here — nobody types a prompt, so
/// nobody can ask for a different picture than the one they have.
const PAINTED: [(&str, &str, &str); 4] = [
    (
        "watercolour",
        "painted in watercolour, soft washes",
        "a watercolor painting, soft washes of colour, paper texture, delicate brushwork",
    ),
    (
        "oil",
        "painted in oils, thick brushwork",
        "an oil painting, thick impasto brushstrokes, rich colour, canvas texture",
    ),
    (
        "pencil",
        "a pencil drawing",
        "a detailed graphite pencil drawing, cross-hatching, on white paper, monochrome",
    ),
    (
        "storybook",
        "a children's book illustration",
        "a children's storybook illustration, gouache, warm and gentle, clean shapes",
    ),
];
const AVOID: &str = "photograph, photo, text, watermark, signature, blurry, deformed";

fn err<E: std::fmt::Display>(e: E) -> Error {
    Error::InvalidData(format!("studio model: {e}"))
}

struct Model {
    config: StableDiffusionConfig,
    tokenizer: Tokenizer,
    text: ClipTextTransformer,
    unet: UNet2DConditionModel,
    vae: AutoEncoderKL,
}

/// Stable Diffusion 1.5, redrawing photos in painted styles.
pub struct DiffusionStudio {
    // Loaded the first time a painted style is asked for — two gigabytes
    // are not fetched, nor held in memory, for a library that never asks.
    // Behind a lock: one picture at a time is all a CPU can do, and two at
    // once would only make both take twice as long.
    model: Mutex<Option<Model>>,
    pixel: PixelStudio,
}

impl std::fmt::Debug for DiffusionStudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiffusionStudio")
            .field("model", &MODEL_ID)
            .finish()
    }
}

impl Default for DiffusionStudio {
    fn default() -> Self {
        Self::new()
    }
}

impl DiffusionStudio {
    /// The provider, with nothing loaded yet.
    pub fn new() -> Self {
        Self {
            model: Mutex::new(None),
            pixel: PixelStudio::new(),
        }
    }

    /// Whether the model is already on this computer — on disk only.
    pub fn present() -> bool {
        let cache = hf_hub::Cache::from_env();
        let repo = cache.model(HF_REPO.to_string());
        [
            "unet/diffusion_pytorch_model.fp16.safetensors",
            "vae/diffusion_pytorch_model.fp16.safetensors",
            "text_encoder/model.fp16.safetensors",
        ]
        .iter()
        .all(|f| repo.get(f).is_some())
            && cache
                .model(TOKENIZER_REPO.to_string())
                .get("tokenizer.json")
                .is_some()
    }

    /// Fetch the model's files from its publisher, without loading them —
    /// what the owner's "get it" does.
    pub fn fetch() -> Result<()> {
        files().map(|_| ())
    }

    /// The provider with its model loaded now — downloading it (cached) if
    /// it is not here yet.
    pub fn load() -> Result<Self> {
        let studio = Self::new();
        *studio.model.lock().unwrap_or_else(|e| e.into_inner()) = Some(Model::load()?);
        Ok(studio)
    }
}

/// The model's files, fetched if they are not here, each checked against
/// its fingerprint: (unet, vae, text encoder, tokenizer).
type Files = (
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
);

fn files() -> Result<Files> {
    let api = hf_hub::api::sync::Api::new().map_err(err)?;
    let repo = api.model(HF_REPO.to_string());
    let get = |file: &str, sha256: &str| -> Result<std::path::PathBuf> {
        let path = repo.get(file).map_err(err)?;
        crate::fingerprint::check(&path, sha256)?;
        Ok(path)
    };
    let unet = get("unet/diffusion_pytorch_model.fp16.safetensors", UNET_SHA256)?;
    let vae = get("vae/diffusion_pytorch_model.fp16.safetensors", VAE_SHA256)?;
    let text = get("text_encoder/model.fp16.safetensors", TEXT_SHA256)?;
    let tokenizer = api
        .model(TOKENIZER_REPO.to_string())
        .get("tokenizer.json")
        .map_err(err)?;
    crate::fingerprint::check(&tokenizer, TOKENIZER_SHA256)?;
    Ok((unet, vae, text, tokenizer))
}

impl Model {
    /// The weights — fetched if they are not here, each checked — loaded.
    fn load() -> Result<Self> {
        let (unet, vae, text, tokenizer) = files()?;
        let device = Device::Cpu;
        // The model was trained at 512; other sizes are set per picture.
        let config = StableDiffusionConfig::v1_5(None, None, None);
        Ok(Self {
            tokenizer: Tokenizer::from_file(tokenizer).map_err(err)?,
            text: sd::build_clip_transformer(&config.clip, text, &device, DType::F32)
                .map_err(err)?,
            unet: config
                .build_unet(unet, &device, 4, false, DType::F32)
                .map_err(err)?,
            vae: config.build_vae(vae, &device, DType::F32).map_err(err)?,
            config,
        })
    }
}

// The files this was proven with; anything else is refused, not run.
const UNET_SHA256: &str = "c83908253f9a64d08c25fc90874c9c8aef9a329ce1ca5fb909d73b0c83d1ea21";
const VAE_SHA256: &str = "4fbcf0ebe55a0984f5a5e00d8c4521d52359af7229bb4d81890039d2aa16dd7c";
const TEXT_SHA256: &str = "77795e2023adcf39bc29a884661950380bd093cf0750a966d473d1718dc9ef4e";
const TOKENIZER_SHA256: &str = "b556ac8c99757ffb677208af34bc8c6721572114111a6e0aaf5fa69ff0b8d842";

impl Model {
    /// What the model is told, as it hears it: the description and, beside
    /// it, what to steer away from.
    fn describe(&self, prompt: &str) -> candle_core::Result<Tensor> {
        let encode = |text: &str| -> candle_core::Result<Tensor> {
            let mut ids = self
                .tokenizer
                .encode(text, true)
                .map_err(candle_core::Error::wrap)?
                .get_ids()
                .to_vec();
            ids.truncate(CONTEXT);
            // Padded with the end-of-text token, as the model was trained.
            let end = *ids.last().unwrap_or(&49407);
            ids.resize(CONTEXT, end);
            let tokens = Tensor::new(ids.as_slice(), &Device::Cpu)?.unsqueeze(0)?;
            self.text.forward(&tokens)
        };
        Tensor::cat(&[encode(AVOID)?, encode(prompt)?], 0)
    }

    fn redraw(&self, source: &RgbImage, prompt: &str) -> candle_core::Result<RgbImage> {
        let (w, h) = source.dimensions();
        let device = Device::Cpu;
        let pixels = Tensor::from_vec(
            source.as_raw().clone(),
            (h as usize, w as usize, 3),
            &device,
        )?
        .permute((2, 0, 1))?
        .to_dtype(DType::F32)?
        .affine(2.0 / 255.0, -1.0)?
        .unsqueeze(0)?;
        let described = self.describe(prompt)?;

        let mut scheduler = self.config.build_scheduler(STEPS)?;
        let first = STEPS - (STEPS as f64 * STRENGTH) as usize;
        let timesteps = scheduler.timesteps().to_vec();
        let clean = (self.vae.encode(&pixels)?.sample()? * VAE_SCALE)?;
        let noise = clean.randn_like(0.0, 1.0)?;
        let mut latents = scheduler.add_noise(&clean, noise, timesteps[first])?;

        for &t in &timesteps[first..] {
            let both = Tensor::cat(&[&latents, &latents], 0)?;
            let both = scheduler.scale_model_input(both, t)?;
            let guess = self.unet.forward(&both, t as f64, &described)?;
            let (away, toward) = (guess.i(0..1)?, guess.i(1..2)?);
            let guess = (&away + ((toward - &away)? * GUIDANCE)?)?;
            latents = scheduler.step(&guess, t, &latents)?;
        }

        let image = self.vae.decode(&(latents / VAE_SCALE)?)?;
        let image = ((image / 2.0)? + 0.5)?
            .clamp(0.0, 1.0)?
            .affine(255.0, 0.0)?
            .to_dtype(DType::U8)?
            .i(0)?
            .permute((1, 2, 0))?
            .flatten_all()?
            .to_vec1::<u8>()?;
        RgbImage::from_raw(w, h, image)
            .ok_or_else(|| candle_core::Error::Msg("the model returned a different size".into()))
    }
}

/// The photo at the model's size: long side [`LONG_SIDE`], both sides a
/// multiple of 64, shape kept as near as that allows.
fn sized(source: &DynamicImage) -> RgbImage {
    let (w, h) = (source.width().max(1) as f64, source.height().max(1) as f64);
    let scale = f64::from(LONG_SIDE) / w.max(h);
    let fit = |side: f64| (((side * scale) / 64.0).round().max(1.0) as u32) * 64;
    imageops::resize(
        &source.to_rgb8(),
        fit(w),
        fit(h),
        imageops::FilterType::Lanczos3,
    )
}

impl Studio for DiffusionStudio {
    fn name(&self) -> &str {
        MODEL_ID
    }

    fn generates(&self) -> bool {
        true
    }

    fn styles(&self) -> Vec<Style> {
        let mut styles: Vec<Style> = PAINTED
            .iter()
            .map(|(name, what, _)| Style { name, what })
            .collect();
        styles.extend(self.pixel.styles());
        styles
    }

    fn make(&self, source: &DynamicImage, op: &StudioOp) -> Result<Made> {
        let prompt = match op {
            StudioOp::Stylize { style } => PAINTED
                .iter()
                .find(|(name, _, _)| name == style)
                .map(|(_, _, prompt)| *prompt),
            _ => None,
        };
        // Restoring, expanding and the plain styles invent nothing: they
        // are the pixel provider's, and stay edits.
        let Some(prompt) = prompt else {
            return self.pixel.make(source, op);
        };
        let mut held = self.model.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_none() {
            *held = Some(Model::load()?);
        }
        let model = held.as_ref().expect("loaded above");
        // A pencil has no colour. Told so, the model still keeps the
        // photo's — at this strength the photo's colours outlast any
        // description — so it is given the photo without them, and what
        // comes back is held to grey.
        let pencil = matches!(op, StudioOp::Stylize { style } if style == "pencil");
        let mut small = sized(source);
        if pencil {
            small = DynamicImage::ImageLuma8(imageops::grayscale(&small)).to_rgb8();
        }
        let mut drawn = model.redraw(&small, prompt).map_err(err)?;
        if pencil {
            drawn = DynamicImage::ImageLuma8(imageops::grayscale(&drawn)).to_rgb8();
        }
        // The model draws small. Twice the size is as far as enlarging a
        // painting goes before it only gets softer.
        let image = imageops::resize(
            &drawn,
            drawn.width() * 2,
            drawn.height() * 2,
            imageops::FilterType::Lanczos3,
        );
        Ok(Made {
            image,
            generated: true,
        })
    }
}
