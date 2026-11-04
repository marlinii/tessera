//! The appearance pass (spec §6 Pass 2 — deep scan): aesthetic scoring,
//! dominant colors, and screenshot/document classification.
//!
//! Everything here is arithmetic over pixels — no model weights, no
//! downloads — but it lives in `tessera-ai` because it is Pass 2 enrichment
//! (the Pro tier), keeping `core`/`index`/`store` free of it. The
//! [`AppearanceAnalyzer`] seam is still a seam: a learned aesthetic scorer
//! (NIMA-class) can replace [`PixelAnalyzer`] later and re-run the pass by
//! bumping `pass_version`, with no re-ingest.
//!
//! Three things fall out of the pass:
//! - **Highlights** — `aesthetic` ranks a photo the owner would actually show.
//! - **Color search** — dominant colors are stored by name and folded into
//!   FTS, so "the red truck" is a keyword query with zero AI in the path.
//! - **Sensitivity auto-tiering** (spec §9.1) — documents, and screenshots
//!   dense enough to be conversations, are promoted `personal → sensitive`.

use std::collections::HashMap;
use std::path::Path;

use image::imageops::FilterType;
use image::DynamicImage;
use tessera_core::{
    AppearanceStore, MediaKind, NewAppearance, OcrStore, PhotoId, PhotoStore, RescueStore, Result,
    SensitivityTier, Swatch,
};
// The free tier already knows how to measure focus and exposure (spec §6
// Pass 1). Pass 2's aesthetic judgement is built on those same numbers rather
// than a second opinion, so the two tiers can never disagree about whether a
// photo is sharp.
use tessera_index::quality::{exposure, sharpness};

/// Side of the square working copy used for color statistics. Small on
/// purpose: dominant colors are a coarse question and this keeps the pass
/// fast enough to run inline after a scan.
const COLOR_SIDE: u32 = 128;

/// A color has to cover at least this share of the frame to be "dominant".
const MIN_COLOR_FRACTION: f32 = 0.08;

/// At most this many dominant colors are kept per photo.
const MAX_COLORS: usize = 3;

/// Text regions needed before an image is considered a page of text.
const DOCUMENT_REGION_COUNT: usize = 8;

/// …and this many characters with them.
///
/// Region count alone is not density. Measured against a real field library,
/// photos carrying a burnt-in overlay — address, timestamp, coordinates, and a
/// map inset full of street labels — cleared eight regions easily, and a
/// bright sky cleared the paper test, so ordinary outdoor photographs were
/// being called documents and tiered `sensitive` for it.
const DOCUMENT_CHARS: usize = 400;

/// Share of near-white pixels that makes a text-dense image a document
/// (paper, or a document-shaped screen) rather than a photo with signage.
const PAPER_FRACTION: f32 = 0.5;

/// Share of pixels in the few most common colors that marks an image as
/// synthetic. Interface chrome is painted in exactly repeated fills, which
/// puts a real capture near 1.0; measured against real photographs (including
/// smooth skies and heavy JPEG smoothing) the worst offender reached 0.59, so
/// this bar leaves photographs alone — the error that matters, since calling
/// a photograph a screenshot takes it out of the owner's highlights.
const FLATNESS_SCREENSHOT: f32 = 0.9;

/// Phone screen sizes in portrait, a strong screenshot signal: phone
/// *cameras* shoot 4:3 or 3:2 frames, never exactly the screen.
///
/// Two deliberate restrictions, both learned from real files:
/// - Desktop resolutions are absent. `1920×1080`, `2560×1440` and `3840×2160`
///   are the standard sizes photographs get exported and downloaded at — every
///   wallpaper on this machine is one — so they say nothing about origin.
/// - Portrait only, because a landscape match is the same mistake wearing a
///   rotation: `1920×1080` is exactly `1080×1920` reversed. A landscape phone
///   screenshot has to earn the label on flatness instead.
const SCREEN_SIZES: &[(u32, u32)] = &[
    (640, 1136),
    (750, 1334),
    (828, 1792),
    (1080, 1920),
    (1080, 2340),
    (1080, 2400),
    (1125, 2436),
    (1170, 2532),
    (1179, 2556),
    (1242, 2688),
    (1284, 2778),
    (1290, 2796),
    (1440, 2560),
    (1440, 3200),
];

/// What the pass knows about a photo besides its pixels. Earlier passes have
/// already run, so their facts are free signal: OCR tells a page of text from
/// a landscape, and missing camera EXIF is what most screenshots look like.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct PhotoSignals {
    /// How many text regions the OCR pass found.
    pub ocr_regions: usize,
    /// How many characters those regions hold — the difference between a page
    /// of text and a photograph with a caption burnt into the corner.
    pub ocr_chars: usize,
    /// Whether EXIF carries camera fields (make, model, exposure, lens).
    pub has_camera_exif: bool,
    /// The original's size, when the pixels being analyzed are a reduced copy.
    ///
    /// Without this a thumbnail looks like a small image, and a 12-megapixel
    /// photograph would be scored as if it were a saved web thumbnail — and a
    /// phone screenshot would stop matching the screen sizes that identify it.
    pub dimensions: Option<(u32, u32)>,
    /// Focus and exposure as measured at ingest, from the original pixels.
    ///
    /// Measured on six real photographs: analysing a 384px thumbnail agrees
    /// with the original on kind, colourfulness (within 0.015) and exposure
    /// (within 0.07), but reads sharpness 0.05–0.32 *higher*, because a
    /// downscale throws away exactly the detail the measurement is looking
    /// for. So focus comes from Pass 1, which saw the real thing.
    pub quality: Option<tessera_core::Quality>,
}

/// Scores a photo's appearance: quality, color, and what kind of image it is.
/// The default implementation is [`PixelAnalyzer`]; a learned scorer is the
/// obvious swap (spec §12).
pub trait AppearanceAnalyzer {
    /// What produced these facts — `"ocrs"`, `"mock"`, a model id.
    ///
    /// Required, and deliberately not defaulted: the library redoes a pass
    /// whose provider changed, which only works if every provider says who it
    /// is. A name beginning with `mock` marks a stand-in, so the library can
    /// say so rather than presenting its output as the real thing
    /// ([`crate::is_stand_in`]).
    fn provider(&self) -> &str;

    /// The appearance-pass revision. Bumping it marks every stored analysis
    /// stale, so a better scorer re-runs the library with no re-ingest.
    fn pass_version(&self) -> i64 {
        // 2: focus and size now come from the original's own measurements, so
        // the pass can read colour from a thumbnail. Every stored analysis
        // was made the other way and is redone.
        // 3: a screenshot is searched for a photograph to rescue (§10.4).
        3
    }

    /// Analyze one image, given the facts earlier passes found.
    ///
    /// `path` accompanies the decoded pixels so implementations that key off
    /// the file (or a model that wants the original bytes) can use it.
    fn analyze(
        &self,
        path: &Path,
        image: &DynamicImage,
        signals: PhotoSignals,
    ) -> Result<NewAppearance>;
}

/// Appearance from pixel statistics alone: focus from high-frequency energy,
/// exposure from the luma histogram, color from a quantized palette, and
/// kind from flatness + screen geometry + the OCR signal.
#[derive(Clone, Debug, Default)]
pub struct PixelAnalyzer;

impl PixelAnalyzer {
    /// Create the analyzer.
    pub fn new() -> Self {
        Self
    }
}

impl AppearanceAnalyzer for PixelAnalyzer {
    fn provider(&self) -> &str {
        // Not a stand-in: measuring colour and focus from pixels is the real
        // implementation, and a learned scorer (spec §12) would be another.
        "pixel"
    }

    fn analyze(
        &self,
        _path: &Path,
        image: &DynamicImage,
        signals: PhotoSignals,
    ) -> Result<NewAppearance> {
        // The pixels may be a reduced copy; the photo's own facts are not.
        let (width, height) = signals
            .dimensions
            .unwrap_or((image.width(), image.height()));
        let color = color_stats(image);
        // Pass 1 measured focus and exposure from the original at ingest. Where
        // that measurement exists it is the better one, and it is free.
        let sharpness = signals
            .quality
            .map_or_else(|| sharpness(image), |q| q.sharpness);
        let exposure = signals
            .quality
            .map_or_else(|| exposure(color.mean_luma, color.clipped), |q| q.exposure);
        let colorfulness = color.colorfulness;

        // Small images are rarely highlight material even when they score
        // well: a saved web thumbnail should not outrank a real photograph.
        let megapixels = (width as f32 * height as f32) / 1_000_000.0;
        let resolution_factor = (megapixels / 2.0).sqrt().clamp(0.6, 1.0);
        let aesthetic = ((0.45 * sharpness + 0.35 * exposure + 0.20 * colorfulness)
            * resolution_factor)
            .clamp(0.0, 1.0);

        let kind = classify(width, height, &color, signals);

        Ok(NewAppearance {
            kind,
            sharpness,
            exposure,
            colorfulness,
            aesthetic,
            colors: color.swatches,
        })
    }
}

/// Decide what kind of image this is (photograph, screenshot, document).
///
/// Document wins over screenshot: a screenshotted bank statement is a
/// document, and tiering it as one is the privacy-safe direction.
fn classify(width: u32, height: u32, color: &ColorStats, signals: PhotoSignals) -> MediaKind {
    let text_dense =
        signals.ocr_regions >= DOCUMENT_REGION_COUNT && signals.ocr_chars >= DOCUMENT_CHARS;
    if text_dense && color.paper >= PAPER_FRACTION {
        return MediaKind::Document;
    }
    let screen_sized = height > width && SCREEN_SIZES.contains(&(width, height));
    if !signals.has_camera_exif && (screen_sized || color.flatness >= FLATNESS_SCREENSHOT) {
        return MediaKind::Screenshot;
    }
    MediaKind::Photo
}

/// Whether a photo's classification marks it `sensitive` (spec §9.1).
///
/// Documents always: IDs, statements, prescriptions and forms are exactly
/// the category the spec names. Screenshots only when they carry enough text
/// to be a conversation — a screenshotted meme is not sensitive, and
/// over-promoting would train the owner to ignore the tier.
pub fn looks_sensitive(kind: MediaKind, ocr_regions: usize) -> bool {
    match kind {
        MediaKind::Document => true,
        MediaKind::Screenshot => ocr_regions >= DOCUMENT_REGION_COUNT,
        MediaKind::Photo => false,
    }
}

/// Color-derived statistics, all from one pass over a small working copy.
struct ColorStats {
    /// Mean luma in `0.0..=1.0`.
    mean_luma: f32,
    /// Share of pixels crushed to black or blown to white.
    clipped: f32,
    /// Hasler–Süsstrunk colorfulness, normalized to `0.0..=1.0`.
    colorfulness: f32,
    /// Share of pixels in the most common quantized colors (high = synthetic).
    flatness: f32,
    /// Share of near-white, near-neutral pixels (paper).
    paper: f32,
    /// Dominant colors, largest share first.
    swatches: Vec<Swatch>,
}

/// One pass over a `COLOR_SIDE`-square copy producing every color statistic.
///
/// Sampled with nearest-neighbor rather than an averaging filter: an
/// interpolating resize invents intermediate values, which would erase the
/// exactly-repeated fills that separate a screen capture from a photograph.
fn color_stats(image: &DynamicImage) -> ColorStats {
    let work = image
        .resize_exact(COLOR_SIDE, COLOR_SIDE, FilterType::Nearest)
        .to_rgb8();
    let total = (COLOR_SIDE * COLOR_SIDE) as f32;

    let mut luma_sum = 0.0f64;
    let mut clipped = 0u32;
    let mut paper = 0u32;
    let mut rg_sum = 0.0f64;
    let mut rg_sq = 0.0f64;
    let mut yb_sum = 0.0f64;
    let mut yb_sq = 0.0f64;
    // 6 bits per channel: tolerant of the few levels of noise a re-encoded
    // screenshot picks up, tight enough that photographic grain scatters
    // across many bins instead of collapsing into one.
    let mut bins: HashMap<u32, u32> = HashMap::new();
    // Per-vocabulary-name accumulators: (count, r_sum, g_sum, b_sum).
    let mut names: Vec<(&'static str, u32, u64, u64, u64)> = Vec::new();

    for p in work.pixels() {
        let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
        let luma = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
        luma_sum += luma as f64;
        if !(0.02..=0.98).contains(&luma) {
            clipped += 1;
        }

        let (hue, sat, val) = rgb_to_hsv(p[0], p[1], p[2]);
        if val > 0.75 && sat < 0.15 {
            paper += 1;
        }

        let rg = r - g;
        let yb = 0.5 * (r + g) - b;
        rg_sum += rg as f64;
        rg_sq += (rg * rg) as f64;
        yb_sum += yb as f64;
        yb_sq += (yb * yb) as f64;

        let bin = ((p[0] as u32 >> 2) << 12) | ((p[1] as u32 >> 2) << 6) | (p[2] as u32 >> 2);
        *bins.entry(bin).or_insert(0) += 1;

        let name = color_name(hue, sat, val);
        match names.iter_mut().find(|e| e.0 == name) {
            Some(e) => {
                e.1 += 1;
                e.2 += p[0] as u64;
                e.3 += p[1] as u64;
                e.4 += p[2] as u64;
            }
            None => names.push((name, 1, p[0] as u64, p[1] as u64, p[2] as u64)),
        }
    }

    let n = total as f64;
    let rg_var = (rg_sq / n) - (rg_sum / n).powi(2);
    let yb_var = (yb_sq / n) - (yb_sum / n).powi(2);
    let colorfulness = ((rg_var.max(0.0) + yb_var.max(0.0)).sqrt()
        + 0.3 * ((rg_sum / n).powi(2) + (yb_sum / n).powi(2)).sqrt())
        / 110.0;

    let mut counts: Vec<u32> = bins.into_values().collect();
    counts.sort_unstable_by(|a, b| b.cmp(a));
    let flatness = counts.iter().take(8).sum::<u32>() as f32 / total;

    names.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let swatches = names
        .iter()
        .take(MAX_COLORS)
        .filter(|e| e.1 as f32 / total >= MIN_COLOR_FRACTION)
        .map(|&(name, count, r, g, b)| {
            let c = count as u64;
            Swatch {
                name: name.to_string(),
                hex: format!(
                    "#{:02x}{:02x}{:02x}",
                    (r / c) as u8,
                    (g / c) as u8,
                    (b / c) as u8
                ),
                fraction: count as f32 / total,
            }
        })
        .collect();

    ColorStats {
        mean_luma: (luma_sum / n) as f32,
        clipped: clipped as f32 / total,
        colorfulness: colorfulness.clamp(0.0, 1.0) as f32,
        flatness,
        paper: paper as f32 / total,
        swatches,
    }
}

/// RGB → HSV with hue in degrees, saturation and value in `0.0..=1.0`.
fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta <= f32::EPSILON {
        0.0
    } else if max == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if max == g {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    let sat = if max <= f32::EPSILON {
        0.0
    } else {
        delta / max
    };
    (hue, sat, max)
}

/// The color vocabulary: the word a person would use, which is also the word
/// they would type into search. Deliberately small — "teal" is findable,
/// "medium aquamarine" is not.
fn color_name(hue: f32, sat: f32, val: f32) -> &'static str {
    if val < 0.15 {
        return "black";
    }
    if sat < 0.12 {
        return if val > 0.82 {
            "white"
        } else if val > 0.35 {
            "gray"
        } else {
            "black"
        };
    }
    // Warm hues go muddy (brown) when dark, and pale (beige) when washed out —
    // skin, sand, wood and walls all land here, and calling them "orange"
    // would make color search useless.
    if (15.0..60.0).contains(&hue) {
        if val < 0.55 {
            return "brown";
        }
        if sat < 0.35 {
            return "beige";
        }
    } else if !(60.0..330.0).contains(&hue) && val < 0.45 {
        return "brown";
    }
    match hue {
        h if !(15.0..345.0).contains(&h) => "red",
        h if h < 45.0 => "orange",
        h if h < 70.0 => "yellow",
        h if h < 165.0 => "green",
        h if h < 200.0 => "teal",
        h if h < 255.0 => "blue",
        h if h < 290.0 => "purple",
        _ => "pink",
    }
}

/// EXIF tags only a camera writes. Their absence is the strongest cheap
/// signal that an image came off a screen rather than a sensor.
const CAMERA_EXIF_KEYS: &[&str] = &[
    "make",
    "model",
    "exposuretime",
    "fnumber",
    "focallength",
    "lensmodel",
    "lensmake",
    "photographicsensitivity",
    "isospeedratings",
];

/// What one run of the appearance pass did.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct AppearanceReport {
    /// How many photos this run claimed from the backlog.
    ///
    /// The scheduler needs this and nothing else to know whether there is
    /// work left: a run that took fewer than it asked for has emptied the
    /// queue. Counting the backlog instead cost 97 ms a time, twelve times a
    /// batch, at fifty thousand photos — more than the work it was pacing.
    pub taken: u64,
    /// Photos analyzed.
    pub analyzed: u64,
    /// Photos classified as screenshots.
    pub screenshots: u64,
    /// Screenshots found to hold a photograph worth rescuing (§10.4).
    pub rescuable: u64,
    /// Photos classified as documents.
    pub documents: u64,
    /// Photos auto-promoted to the `sensitive` tier (spec §9.1).
    pub tiered_sensitive: u64,
}

/// Ties an [`AppearanceAnalyzer`] to a store that is a [`PhotoStore`], an
/// [`AppearanceStore`], and an [`OcrStore`] (the pass reads the OCR facts as
/// classification signal). `A` may be a trait object, so the daemon can hold
/// a boxed analyzer chosen at runtime.
pub struct AppearanceIndex<'a, A: ?Sized, S> {
    analyzer: &'a A,
    store: &'a S,
    thumbnails: Option<&'a tessera_index::ThumbnailCache>,
}

impl<'a, A, S> AppearanceIndex<'a, A, S>
where
    A: AppearanceAnalyzer + ?Sized,
    S: PhotoStore + AppearanceStore + OcrStore + RescueStore + tessera_core::BrainStore,
{
    /// Create the appearance pass over `analyzer` and `store`.
    pub fn new(analyzer: &'a A, store: &'a S) -> Self {
        Self {
            analyzer,
            store,
            thumbnails: None,
        }
    }

    /// Read from cached thumbnails where they exist, instead of decoding a
    /// twelve-megapixel original to measure colour on a 128-pixel square.
    ///
    /// Sound because what the thumbnail cannot answer is not asked of it: the
    /// photo's true size and its focus come from the record, measured at
    /// ingest from the original, and only colour and flatness are read from
    /// these pixels. Measured on six real photographs and a synthetic
    /// screenshot, that split classifies every one of them identically, and
    /// agrees on colourfulness within 0.015.
    ///
    /// What it buys, measured on 120 real 12-megapixel field photos: 17.0
    /// seconds of work becomes 0.30 — 57× — because the decode was all of
    /// it.
    pub fn with_thumbnails(mut self, cache: &'a tessera_index::ThumbnailCache) -> Self {
        self.thumbnails = Some(cache);
        self
    }

    /// Photos still needing analysis at the current pass version.
    pub fn pending(&self) -> Result<Vec<PhotoId>> {
        self.store
            .photos_needing_appearance(self.analyzer.pass_version(), usize::MAX)
    }
    /// How many that is, without listing them.
    pub fn pending_count(&self) -> Result<u64> {
        self.store
            .count_photos_needing_appearance(self.analyzer.pass_version())
    }

    /// Analyze up to `batch` pending photos. Files that can't be decoded are
    /// skipped (they'll retry next pass).
    pub fn index_pending(&self, batch: usize) -> Result<AppearanceReport> {
        self.index_pending_with(batch, |_, _| {})
    }

    /// Like [`AppearanceIndex::index_pending`], invoking `on_photo` for each
    /// analyzed photo (for progress reporting).
    pub fn index_pending_with(
        &self,
        batch: usize,
        mut on_photo: impl FnMut(PhotoId, &NewAppearance),
    ) -> Result<AppearanceReport> {
        let version = self.analyzer.pass_version();
        let ids = self.store.photos_needing_appearance(version, batch)?;
        let mut report = AppearanceReport {
            taken: ids.len() as u64,
            ..AppearanceReport::default()
        };
        for id in ids {
            let Some(photo) = self.store.get_photo(id)? else {
                continue;
            };
            let small = self
                .thumbnails
                .and_then(|cache| cache.load(&photo.content_hash));
            let reduced = small.is_some();
            let image = match small {
                Some(image) => image,
                None => match tessera_index::decode::open(Path::new(&photo.file_path)) {
                    Ok(image) => image,
                    Err(_) => continue,
                },
            };
            let text = self.store.ocr_for(id)?;
            let ocr_regions = text.len();
            let ocr_chars: usize = text.iter().map(|r| r.text.chars().count()).sum();
            let has_camera_exif = self.store.list_exif(id)?.iter().any(|e| {
                let key = e.key.to_lowercase().replace(' ', "");
                CAMERA_EXIF_KEYS.contains(&key.as_str())
            });
            let signals = PhotoSignals {
                ocr_regions,
                ocr_chars,
                has_camera_exif,
                dimensions: photo.width.zip(photo.height),
                quality: photo.quality,
            };
            let appearance = self
                .analyzer
                .analyze(Path::new(&photo.file_path), &image, signals)?;
            self.store.put_appearance(id, version, &appearance)?;

            // A screenshot may hold a photograph worth keeping on its own
            // (§10.4). Looked for in the original: a thumbnail's fills are
            // no longer exactly flat, and flat is what tells chrome apart.
            if appearance.kind == MediaKind::Screenshot {
                let original = if reduced {
                    tessera_index::decode::open(Path::new(&photo.file_path)).ok()
                } else {
                    None
                };
                if let Some(within) =
                    crate::rescue::photo_within(original.as_ref().unwrap_or(&image))
                {
                    self.store.put_photo_within(id, within)?;
                    report.rescuable += 1;
                }
            }

            report.analyzed += 1;
            match appearance.kind {
                MediaKind::Screenshot => report.screenshots += 1,
                MediaKind::Document => report.documents += 1,
                MediaKind::Photo => {}
            }
            on_photo(id, &appearance);

            // Auto-tiering only ever promotes the default tier; a tier the
            // user chose (or a vault) is never touched — nor one they set
            // back to the default themselves.
            if photo.sensitivity_tier == SensitivityTier::Personal
                && looks_sensitive(appearance.kind, ocr_regions)
                && !tessera_core::store::owner_tiered(self.store, id)?
            {
                self.store.set_sensitivity(id, SensitivityTier::Sensitive)?;
                report.tiered_sensitive += 1;
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn solid(w: u32, h: u32, rgb: [u8; 3]) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_pixel(w, h, Rgb(rgb)))
    }

    /// A deterministic pseudo-photo: fine-grained noise over a color ramp, so
    /// it has both high-frequency detail and a spread of colors.
    fn noisy(w: u32, h: u32) -> DynamicImage {
        let mut img = RgbImage::new(w, h);
        let mut seed = 0x243f_6a88u32;
        for (x, y, px) in img.enumerate_pixels_mut() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = (seed >> 16) as u8;
            *px = Rgb([(x as u8).wrapping_add(n), (y as u8).wrapping_add(n >> 1), n]);
        }
        DynamicImage::ImageRgb8(img)
    }

    fn analyze(image: &DynamicImage, signals: PhotoSignals) -> NewAppearance {
        PixelAnalyzer::new()
            .analyze(Path::new("/x/photo.jpg"), image, signals)
            .unwrap()
    }

    #[test]
    fn names_the_obvious_colors() {
        for (rgb, want) in [
            ([220u8, 30, 30], "red"),
            ([30, 180, 60], "green"),
            ([40, 70, 210], "blue"),
            ([250, 250, 250], "white"),
            ([8, 8, 8], "black"),
            ([128, 128, 128], "gray"),
            ([120, 75, 30], "brown"),
            ([230, 210, 180], "beige"),
            ([20, 180, 190], "teal"),
        ] {
            let out = analyze(&solid(64, 64, rgb), PhotoSignals::default());
            assert_eq!(out.colors.len(), 1, "{want}: one dominant color");
            assert_eq!(out.colors[0].name, want, "rgb {rgb:?}");
            assert!((out.colors[0].fraction - 1.0).abs() < 1e-3);
        }
    }

    #[test]
    fn swatch_hex_is_the_actual_color() {
        let out = analyze(&solid(64, 64, [220, 30, 30]), PhotoSignals::default());
        assert_eq!(out.colors[0].hex, "#dc1e1e");
    }

    #[test]
    fn blur_lowers_sharpness_and_aesthetic() {
        let sharp = noisy(600, 400);
        let blurred = DynamicImage::ImageRgb8(image::imageops::blur(&sharp.to_rgb8(), 4.0));
        let sharp = analyze(&sharp, PhotoSignals::default());
        let blurred = analyze(&blurred, PhotoSignals::default());
        assert!(
            sharp.sharpness > blurred.sharpness + 0.2,
            "sharp {} vs blurred {}",
            sharp.sharpness,
            blurred.sharpness
        );
        assert!(sharp.aesthetic > blurred.aesthetic);
    }

    #[test]
    fn black_and_white_frames_score_badly() {
        let black = analyze(&solid(600, 400, [0, 0, 0]), PhotoSignals::default());
        let white = analyze(&solid(600, 400, [255, 255, 255]), PhotoSignals::default());
        assert_eq!(black.exposure, 0.0);
        assert_eq!(white.exposure, 0.0);
        assert!(black.aesthetic < 0.1);
        assert!(white.aesthetic < 0.1);
    }

    #[test]
    fn photo_with_camera_exif_is_never_a_screenshot() {
        // Flat pixels *and* phone-screen dimensions — but a camera took it.
        let flat = solid(1080, 1920, [90, 140, 200]);
        let with_camera = analyze(
            &flat,
            PhotoSignals {
                ocr_regions: 0,
                ocr_chars: 0,
                has_camera_exif: true,
                ..PhotoSignals::default()
            },
        );
        assert_eq!(with_camera.kind, MediaKind::Photo);

        let without = analyze(&flat, PhotoSignals::default());
        assert_eq!(without.kind, MediaKind::Screenshot);
    }

    #[test]
    fn flat_synthetic_image_is_a_screenshot() {
        // Not a screen-sized frame, but almost all pixels are two flat fills.
        let mut img = RgbImage::from_pixel(900, 700, Rgb([245, 245, 247]));
        for (_, y, px) in img.enumerate_pixels_mut() {
            if y < 80 {
                *px = Rgb([30, 30, 40]);
            }
        }
        let out = analyze(&DynamicImage::ImageRgb8(img), PhotoSignals::default());
        assert_eq!(out.kind, MediaKind::Screenshot);
        // …while a noisy photograph of the same size is not.
        let photo = analyze(&noisy(900, 700), PhotoSignals::default());
        assert_eq!(photo.kind, MediaKind::Photo);
    }

    /// Regression: a smooth, softly-lit photograph exported at a standard
    /// desktop resolution — exactly what a wallpaper or a shared download
    /// looks like. Real images of this shape were read as screenshots when
    /// desktop sizes counted as evidence and the flatness bar sat at 0.55.
    #[test]
    fn a_smooth_photo_at_desktop_resolution_is_still_a_photo() {
        let (w, h) = (1920u32, 1080u32);
        let mut img = RgbImage::new(w, h);
        let mut seed = 0x51ed_2701u32;
        for (x, y, px) in img.enumerate_pixels_mut() {
            // A sky-like vertical gradient with a little sensor grain.
            let sky = 120.0 + 90.0 * (1.0 - y as f32 / h as f32) + 12.0 * (x as f32 / w as f32);
            let mut ch = [0u8; 3];
            for (i, out) in ch.iter_mut().enumerate() {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let grain = ((seed >> 16) & 0xff) as i32 - 128;
                let tint = [0.82, 0.9, 1.0][i];
                *out = (sky * tint + grain as f32 * 4.0 / 128.0).clamp(0.0, 255.0) as u8;
            }
            *px = Rgb(ch);
        }
        let out = analyze(&DynamicImage::ImageRgb8(img), PhotoSignals::default());
        assert_eq!(out.kind, MediaKind::Photo);
    }

    #[test]
    fn text_dense_paper_is_a_document() {
        let paper = solid(1200, 1600, [250, 249, 246]);
        let signals = PhotoSignals {
            ocr_regions: 20,
            ocr_chars: 900,
            has_camera_exif: true,
            ..PhotoSignals::default()
        };
        assert_eq!(analyze(&paper, signals).kind, MediaKind::Document);

        // A photograph with a couple of signs in it is not a document.
        let scene = noisy(1200, 1600);
        let signs = PhotoSignals {
            ocr_regions: 3,
            ocr_chars: 30,
            has_camera_exif: true,
            ..PhotoSignals::default()
        };
        assert_eq!(analyze(&scene, signs).kind, MediaKind::Photo);
    }

    #[test]
    fn a_photo_with_an_overlay_is_not_a_document() {
        // A field photo: bright sky (so the paper test passes) with an
        // address-and-timestamp overlay and a map inset (so the region count
        // passes). Against a real library this combination was calling
        // ordinary outdoor photographs documents, and tiering them sensitive.
        let bright = solid(3000, 4000, [235, 238, 242]);
        let overlay = PhotoSignals {
            ocr_regions: 21,
            ocr_chars: 260,
            has_camera_exif: true,
            ..PhotoSignals::default()
        };
        assert_eq!(analyze(&bright, overlay).kind, MediaKind::Photo);

        // A page of the same brightness, carrying a page's worth of text, is.
        let page = PhotoSignals {
            ocr_regions: 40,
            ocr_chars: 1800,
            has_camera_exif: true,
            ..PhotoSignals::default()
        };
        assert_eq!(analyze(&bright, page).kind, MediaKind::Document);
    }

    #[test]
    fn sensitivity_follows_classification() {
        // Documents always; screenshots only when text-dense enough to be a
        // conversation; photographs never.
        assert!(looks_sensitive(MediaKind::Document, 0));
        assert!(looks_sensitive(MediaKind::Screenshot, 12));
        assert!(!looks_sensitive(MediaKind::Screenshot, 2));
        assert!(!looks_sensitive(MediaKind::Photo, 40));
    }
}
