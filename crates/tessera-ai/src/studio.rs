//! Studio (spec §11): making a new picture from one the library holds —
//! restoring it, restyling it, giving it more room.
//!
//! The seam is [`Studio`]: a source image and an [`StudioOp`] in, a new
//! image out, with one fact attached that nothing downstream may lose —
//! **whether a trained model generated any of the pixels** ([`Made::generated`]).
//! That fact decides how the result is labelled for ever after (Design
//! Law 8): in the library, on the tile, and in the signed manifest inside
//! the file.
//!
//! [`PixelStudio`] is the provider every build has. It is ordinary image
//! arithmetic — levels, filters, a blurred surround — with no model and no
//! weights, so what it makes is *edited*, never *generated*, and it says
//! so. A generative provider (diffusion, behind a feature) fills the same
//! seam and says the opposite.
//!
//! The original is never an operand of any of this: a provider is handed
//! decoded pixels and returns new ones.

use image::{imageops, DynamicImage, GrayImage, Rgb, RgbImage};
use serde::Serialize;
use serde_json::Value;
use tessera_core::{Error, Result};

/// One thing Studio can do to a photo.
#[derive(Clone, PartialEq, Debug, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum StudioOp {
    /// Repair: bring back faded tones, take out a colour cast, sharpen —
    /// and, asked to, enlarge.
    Restore {
        /// Double the size as well (small pictures only).
        upscale: bool,
    },
    /// Redraw in a style the provider offers.
    Stylize {
        /// One of the provider's [`Studio::styles`].
        style: String,
    },
    /// Give the picture more room, out to an aspect ratio.
    Expand {
        /// Width part of the ratio.
        width: u32,
        /// Height part of the ratio.
        height: u32,
    },
}

/// The op names Studio answers to — what tells a Studio request from an
/// ordinary edit in the same list.
pub const STUDIO_OPS: [&str; 3] = ["restore", "stylize", "expand"];

impl StudioOp {
    /// Read one op from `{"op": "restore", …}`.
    pub fn parse(value: &Value) -> Result<Self> {
        let bad = |m: &str| Error::InvalidData(m.to_string());
        match value["op"].as_str() {
            Some("restore") => Ok(StudioOp::Restore {
                upscale: value["upscale"].as_bool().unwrap_or(false),
            }),
            Some("stylize") => Ok(StudioOp::Stylize {
                style: value["style"]
                    .as_str()
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| bad("stylize needs a style"))?,
            }),
            Some("expand") => {
                let aspect = value["aspect"]
                    .as_str()
                    .ok_or_else(|| bad("expand needs an aspect, like \"16:9\""))?;
                let (w, h) = aspect
                    .split_once(':')
                    .and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?)))
                    .filter(|(w, h): &(u32, u32)| (1..=100).contains(w) && (1..=100).contains(h))
                    .ok_or_else(|| bad("an aspect is two small numbers, like \"16:9\""))?;
                Ok(StudioOp::Expand {
                    width: w,
                    height: h,
                })
            }
            _ => Err(bad("Studio does restore, stylize and expand")),
        }
    }

    /// What this is, in the words a manifest and a screen use.
    pub fn describe(&self) -> String {
        match self {
            StudioOp::Restore { upscale: false } => "restore".into(),
            StudioOp::Restore { upscale: true } => "restore and enlarge".into(),
            StudioOp::Stylize { style } => format!("stylize: {style}"),
            StudioOp::Expand { width, height } => format!("expand to {width}:{height}"),
        }
    }
}

/// A style a provider offers.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Style {
    /// What to ask for.
    pub name: &'static str,
    /// What it looks like, for the person choosing.
    pub what: &'static str,
}

/// What a provider made.
#[derive(Clone, Debug)]
pub struct Made {
    /// The new picture.
    pub image: RgbImage,
    /// Whether a trained model generated any of it. Decided by the
    /// provider, per result — never assumed by a caller.
    pub generated: bool,
}

/// Makes new pictures from old ones.
pub trait Studio: Send + Sync {
    /// The provider's name — recorded with everything it makes.
    fn name(&self) -> &str;

    /// Whether this provider uses a trained model at all: what the owner is
    /// told before they ask it for anything.
    fn generates(&self) -> bool;

    /// The styles it can redraw in.
    fn styles(&self) -> Vec<Style>;

    /// Make a new picture from `source`.
    fn make(&self, source: &DynamicImage, op: &StudioOp) -> Result<Made>;
}

/// Studio without a model: levels, filters and a blurred surround.
///
/// Everything here is arithmetic on the pixels that are there. It cannot
/// invent a face, a sky, or a detail that was not photographed — so its
/// results are edits, and are labelled as edits.
#[derive(Clone, Copy, Debug, Default)]
pub struct PixelStudio;

impl PixelStudio {
    /// The provider.
    pub fn new() -> Self {
        Self
    }
}

/// Enlarging is for small pictures; past this the result is only bigger.
const UPSCALE_LIMIT: u32 = 2400;

impl Studio for PixelStudio {
    fn name(&self) -> &str {
        "pixel"
    }

    fn generates(&self) -> bool {
        false
    }

    fn styles(&self) -> Vec<Style> {
        vec![
            Style {
                name: "mono",
                what: "black and white, with a little more contrast",
            },
            Style {
                name: "sepia",
                what: "the brown of an old print",
            },
            Style {
                name: "vivid",
                what: "richer colour",
            },
            Style {
                name: "ink",
                what: "black shapes on white paper, like a stamp",
            },
            Style {
                name: "poster",
                what: "a few flat colours, like a print",
            },
        ]
    }

    fn make(&self, source: &DynamicImage, op: &StudioOp) -> Result<Made> {
        let rgb = source.to_rgb8();
        let image = match op {
            StudioOp::Restore { upscale } => restore(rgb, *upscale)?,
            StudioOp::Stylize { style } => stylize(rgb, style)?,
            StudioOp::Expand { width, height } => expand(&rgb, *width, *height)?,
        };
        Ok(Made {
            image,
            generated: false,
        })
    }
}

/// The value below which `fraction` of a channel's pixels fall.
fn percentile(histogram: &[u64; 256], total: u64, fraction: f64) -> u8 {
    let target = (total as f64 * fraction) as u64;
    let mut seen = 0;
    for (value, count) in histogram.iter().enumerate() {
        seen += count;
        if seen > target {
            return value as u8;
        }
    }
    255
}

/// Stretch each channel so its darkest and lightest half-percent sit at
/// black and white. A faded print gets its range back; a print gone yellow
/// loses the cast, because each channel is stretched by itself.
fn restore(mut rgb: RgbImage, upscale: bool) -> Result<RgbImage> {
    let total = u64::from(rgb.width()) * u64::from(rgb.height());
    let mut histograms = [[0u64; 256]; 3];
    for pixel in rgb.pixels() {
        for c in 0..3 {
            histograms[c][pixel[c] as usize] += 1;
        }
    }
    let mut curves = [[0u8; 256]; 3];
    for c in 0..3 {
        let low = f32::from(percentile(&histograms[c], total, 0.005));
        let high = f32::from(percentile(&histograms[c], total, 0.995));
        // A channel that is one flat value has no range to give back.
        let span = (high - low).max(1.0);
        for (value, out) in curves[c].iter_mut().enumerate() {
            *out = (((value as f32 - low) / span) * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    for pixel in rgb.pixels_mut() {
        for c in 0..3 {
            pixel[c] = curves[c][pixel[c] as usize];
        }
    }
    let long = rgb.width().max(rgb.height());
    let image = if upscale {
        if long > UPSCALE_LIMIT {
            return Err(Error::InvalidData(format!(
                "this picture is already {long} pixels on its long side; enlarging is for small ones"
            )));
        }
        imageops::resize(
            &rgb,
            rgb.width() * 2,
            rgb.height() * 2,
            imageops::FilterType::Lanczos3,
        )
    } else {
        rgb
    };
    // A light sharpening: enough to firm a soft scan, not enough to ring.
    Ok(imageops::unsharpen(&image, 1.2, 3))
}

fn luma(p: &Rgb<u8>) -> f32 {
    0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
}

fn stylize(mut rgb: RgbImage, style: &str) -> Result<RgbImage> {
    match style {
        "mono" => {
            for p in rgb.pixels_mut() {
                let v = ((luma(p) - 128.0) * 1.12 + 128.0).clamp(0.0, 255.0) as u8;
                *p = Rgb([v, v, v]);
            }
        }
        "sepia" => {
            for p in rgb.pixels_mut() {
                let v = luma(p);
                *p = Rgb([
                    (v * 1.07 + 18.0).min(255.0) as u8,
                    (v * 0.92 + 8.0).min(255.0) as u8,
                    (v * 0.72).min(255.0) as u8,
                ]);
            }
        }
        "vivid" => {
            for p in rgb.pixels_mut() {
                let v = luma(p);
                for c in 0..3 {
                    let rich = v + (f32::from(p[c]) - v) * 1.4;
                    p[c] = ((rich - 128.0) * 1.06 + 128.0).clamp(0.0, 255.0) as u8;
                }
            }
        }
        "ink" => {
            // The old darkroom trick: the picture divided by a blurred copy
            // of itself keeps only where it changes — its lines. Smoothed
            // first, so leaves and grain do not each become a line.
            let long = rgb.width().max(rgb.height()) as f32;
            let gray: GrayImage =
                imageops::fast_blur(&imageops::grayscale(&rgb), (long / 700.0).max(0.8));
            let soft = imageops::fast_blur(&gray, (long / 110.0).max(2.0));
            for (x, y, p) in rgb.enumerate_pixels_mut() {
                let (g, s) = (
                    f32::from(gray.get_pixel(x, y)[0]),
                    f32::from(soft.get_pixel(x, y)[0]).max(1.0),
                );
                // Paper where the picture is as light as its surroundings;
                // ink where it is darker, deeper the darker it is.
                let line = ((g / s - 0.55) / 0.45).clamp(0.0, 1.0);
                let v = (line * line * 255.0) as u8;
                *p = Rgb([v, v, v]);
            }
        }
        "poster" => {
            // Flat areas of a few tones, colour kept: the tones are steps
            // of lightness, so an area is one colour and not a speckle of
            // three channels each rounding its own way.
            let sigma = (rgb.width().max(rgb.height()) as f32 / 220.0).max(1.0);
            rgb = imageops::fast_blur(&rgb, sigma);
            for p in rgb.pixels_mut() {
                let v = luma(p).max(1.0);
                let step = ((v / 255.0 * 5.0).round() / 5.0 * 255.0).max(12.0);
                for c in 0..3 {
                    let rich = v + (f32::from(p[c]) - v) * 1.25;
                    p[c] = (rich * step / v).clamp(0.0, 255.0) as u8;
                }
            }
        }
        other => {
            return Err(Error::InvalidData(format!(
                "no style called \"{other}\" here — there are mono, sepia, vivid, ink and poster"
            )))
        }
    }
    Ok(rgb)
}

/// The picture, whole, on a canvas of the asked-for shape; the room around
/// it filled with a soft, darkened blur of the picture itself. Nothing is
/// invented: what is new is the picture again, out of focus.
fn expand(rgb: &RgbImage, aspect_w: u32, aspect_h: u32) -> Result<RgbImage> {
    let (w, h) = rgb.dimensions();
    // The smallest canvas of that shape the picture fits in.
    let (cw, ch) = if u64::from(w) * u64::from(aspect_h) >= u64::from(h) * u64::from(aspect_w) {
        (
            w,
            (u64::from(w) * u64::from(aspect_h)).div_ceil(u64::from(aspect_w)) as u32,
        )
    } else {
        (
            (u64::from(h) * u64::from(aspect_w)).div_ceil(u64::from(aspect_h)) as u32,
            h,
        )
    };
    if cw.abs_diff(w) <= 1 && ch.abs_diff(h) <= 1 {
        return Err(Error::InvalidData(format!(
            "this picture is already {aspect_w}:{aspect_h}"
        )));
    }
    // Blur small and enlarge: a wide blur costs nothing this way, and a
    // background wants no detail anyway.
    let small = imageops::resize(rgb, 96, 96, imageops::FilterType::Triangle);
    let soft = imageops::fast_blur(&small, 6.0);
    let mut canvas = imageops::resize(&soft, cw, ch, imageops::FilterType::CatmullRom);
    for p in canvas.pixels_mut() {
        for c in 0..3 {
            p[c] = (f32::from(p[c]) * 0.72) as u8;
        }
    }
    imageops::replace(
        &mut canvas,
        rgb,
        i64::from((cw - w) / 2),
        i64::from((ch - h) / 2),
    );
    Ok(canvas)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A faded, yellowed scan: little range, and less blue than red.
    fn faded() -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(120, 80, |x, y| {
            let v = 110 + ((x + y) % 60) as u8;
            Rgb([v, v - 10, v - 45])
        }))
    }

    fn range(image: &RgbImage, c: usize) -> (u8, u8) {
        let values = image.pixels().map(|p| p[c]);
        (values.clone().min().unwrap(), values.max().unwrap())
    }

    #[test]
    fn ops_are_read_from_json_and_refused_when_they_make_no_sense() {
        assert_eq!(
            StudioOp::parse(&json!({"op": "restore", "upscale": true})).unwrap(),
            StudioOp::Restore { upscale: true }
        );
        assert_eq!(
            StudioOp::parse(&json!({"op": "stylize", "style": " Sketch "})).unwrap(),
            StudioOp::Stylize {
                style: "sketch".into()
            }
        );
        assert_eq!(
            StudioOp::parse(&json!({"op": "expand", "aspect": "16:9"})).unwrap(),
            StudioOp::Expand {
                width: 16,
                height: 9
            }
        );
        for bad in [
            json!({"op": "caption"}),
            json!({"op": "stylize"}),
            json!({"op": "expand", "aspect": "wide"}),
            json!({"op": "expand", "aspect": "0:9"}),
        ] {
            assert!(StudioOp::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn restoring_gives_a_faded_print_its_range_back_and_takes_out_the_cast() {
        let before = faded().to_rgb8();
        let made = PixelStudio
            .make(&faded(), &StudioOp::Restore { upscale: false })
            .unwrap();
        assert!(!made.generated, "arithmetic is not generation");
        assert_eq!(made.image.dimensions(), before.dimensions());
        for c in 0..3 {
            let (low, high) = range(&made.image, c);
            assert!(low < 20 && high > 235, "channel {c}: {low}..{high}");
        }
        // Blue was 45 under red; now the two sit together.
        let mean = |img: &RgbImage, c: usize| {
            img.pixels().map(|p| f64::from(p[c])).sum::<f64>()
                / f64::from(img.width() * img.height())
        };
        assert!((mean(&before, 0) - mean(&before, 2)).abs() > 40.0);
        assert!((mean(&made.image, 0) - mean(&made.image, 2)).abs() < 8.0);

        let big = PixelStudio
            .make(&faded(), &StudioOp::Restore { upscale: true })
            .unwrap();
        assert_eq!(big.image.dimensions(), (240, 160));
        let huge = DynamicImage::new_rgb8(3000, 10);
        assert!(PixelStudio
            .make(&huge, &StudioOp::Restore { upscale: true })
            .is_err());
    }

    #[test]
    fn every_style_offered_can_be_made_and_no_other() {
        let source = faded();
        for style in PixelStudio.styles() {
            let made = PixelStudio
                .make(
                    &source,
                    &StudioOp::Stylize {
                        style: style.name.into(),
                    },
                )
                .unwrap();
            assert_eq!(made.image.dimensions(), (120, 80), "{}", style.name);
            assert_ne!(
                made.image,
                source.to_rgb8(),
                "{} changes the picture",
                style.name
            );
            assert!(!made.generated);
        }
        let mono = PixelStudio
            .make(
                &source,
                &StudioOp::Stylize {
                    style: "mono".into(),
                },
            )
            .unwrap();
        assert!(mono.image.pixels().all(|p| p[0] == p[1] && p[1] == p[2]));
        assert!(PixelStudio
            .make(
                &source,
                &StudioOp::Stylize {
                    style: "ghibli".into()
                }
            )
            .is_err());
    }

    #[test]
    fn expanding_keeps_the_whole_picture_in_the_middle_of_the_new_shape() {
        let source = faded();
        let made = PixelStudio
            .make(
                &source,
                &StudioOp::Expand {
                    width: 1,
                    height: 1,
                },
            )
            .unwrap();
        assert_eq!(made.image.dimensions(), (120, 120));
        // The picture itself, untouched, twenty rows down.
        let original = source.to_rgb8();
        for (x, y) in [(0, 0), (60, 40), (119, 79)] {
            assert_eq!(made.image.get_pixel(x, y + 20), original.get_pixel(x, y));
        }
        // And taller, when asked for taller than it is.
        let tall = PixelStudio
            .make(
                &source,
                &StudioOp::Expand {
                    width: 9,
                    height: 16,
                },
            )
            .unwrap();
        assert_eq!(tall.image.dimensions(), (120, 214));
        assert!(PixelStudio
            .make(
                &source,
                &StudioOp::Expand {
                    width: 3,
                    height: 2
                }
            )
            .is_err());
    }
}
