//! Non-destructive editing (spec §8.3 `preview_edit` / `commit_edit`).
//!
//! **The original is never opened for writing.** An edit reads the source
//! frame, composes a new image, and writes it somewhere else — first as a
//! preview the owner can look at and reject, then, only on confirmation, as a
//! new file in the library's own edits directory. Nothing is written into the
//! folders the owner pointed Tessera at; their photo library on disk stays
//! exactly as they arranged it.
//!
//! Rendering is local arithmetic with a bundled font: no model, no network,
//! no service. A caption is drawn onto pixels here, on this machine, or it
//! doesn't happen.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ab_glyph::{Font, FontRef, Glyph, PxScale, ScaleFont};
use image::{DynamicImage, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use tessera_core::{Error, Result};

/// The bundled typeface. Shipping it (rather than reaching for a system font)
/// keeps rendering identical on every machine and keeps the feature working
/// on a box with no fonts installed at all.
const FONT: &[u8] = include_bytes!("../data/fonts/DejaVuSans-Bold.ttf");

/// Where a caption sits in the frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionPosition {
    /// Along the top edge.
    Top,
    /// Across the middle.
    Center,
    /// Along the bottom edge — the meme-caption default.
    #[default]
    Bottom,
}

/// How large a caption is drawn, relative to the frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionSize {
    /// Discreet.
    Small,
    /// Readable at a glance.
    #[default]
    Medium,
    /// Unmissable.
    Large,
}

impl CaptionSize {
    /// Cap height as a fraction of the frame's shorter side.
    fn fraction(self) -> f32 {
        match self {
            CaptionSize::Small => 0.045,
            CaptionSize::Medium => 0.075,
            CaptionSize::Large => 0.11,
        }
    }
}

/// One edit operation. A list of these is the whole edit language for now —
/// deliberately small, and shaped so more operations slot in without changing
/// what a committed edit means.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum EditOp {
    /// Draw text over the image.
    Caption {
        /// The words to draw.
        text: String,
        /// Where they sit.
        #[serde(default)]
        position: CaptionPosition,
        /// How big they are.
        #[serde(default)]
        size: CaptionSize,
    },
}

/// Drafts nobody decided on are swept after this long. An abandoned draft is
/// a copy of someone's photo sitting in a cache; keeping it forever is a
/// small privacy leak for no benefit.
const DRAFT_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// A rendered draft, waiting for the owner to accept or reject it.
#[derive(Clone, PartialEq, Debug)]
pub struct Preview {
    /// Stable handle for this draft (derived from the source and the ops, so
    /// asking for the same edit twice costs one render).
    pub token: String,
    /// Where the draft image is on disk.
    pub path: PathBuf,
    /// Draft width in pixels.
    pub width: u32,
    /// Draft height in pixels.
    pub height: u32,
}

/// Renders drafts into a scratch directory and hands them over on commit.
///
/// Drafts are full-resolution: what the owner approves is exactly the file
/// that lands in the library, not a re-render they never saw.
#[derive(Clone, Debug)]
pub struct EditWorkshop {
    drafts: PathBuf,
}

impl EditWorkshop {
    /// Create a workshop that keeps its drafts under `drafts`.
    pub fn new(drafts: impl Into<PathBuf>) -> Self {
        Self {
            drafts: drafts.into(),
        }
    }

    /// The directory drafts live in.
    pub fn draft_dir(&self) -> &Path {
        &self.drafts
    }

    /// Render `ops` over `source` into a draft. The source file is opened
    /// read-only and never written back.
    pub fn render(&self, source: &Path, ops: &[EditOp]) -> Result<Preview> {
        if ops.is_empty() {
            return Err(Error::InvalidData("an edit needs at least one op".into()));
        }
        let image = crate::decode::open(source)
            .map_err(|e| Error::InvalidData(format!("cannot read {}: {e}", source.display())))?;
        let mut canvas = image.to_rgba8();
        for op in ops {
            match op {
                EditOp::Caption {
                    text,
                    position,
                    size,
                } => draw_caption(&mut canvas, text, *position, *size)?,
            }
        }

        self.sweep();
        let token = draft_token(source, ops);
        let lossless = source
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"));
        let path = self
            .drafts
            .join(format!("{token}.{}", if lossless { "png" } else { "jpg" }));
        std::fs::create_dir_all(&self.drafts)
            .map_err(|e| Error::InvalidData(format!("cannot create draft dir: {e}")))?;

        let (width, height) = canvas.dimensions();
        let mut bytes = std::io::Cursor::new(Vec::new());
        let encoded = if lossless {
            DynamicImage::ImageRgba8(canvas).write_to(&mut bytes, image::ImageFormat::Png)
        } else {
            // JPEG has no alpha; the composed frame is opaque anyway.
            DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(canvas).to_rgb8())
                .write_to(&mut bytes, image::ImageFormat::Jpeg)
        };
        encoded.map_err(|e| Error::InvalidData(format!("cannot write draft: {e}")))?;
        // Sealed when the library is encrypted (`tessera_core::sealed`).
        tessera_core::sealed::write(&path, bytes.get_ref())
            .map_err(|e| Error::InvalidData(format!("cannot write draft: {e}")))?;

        Ok(Preview {
            token,
            path,
            width,
            height,
        })
    }

    /// Delete drafts (and their notes) nobody decided on within [`DRAFT_TTL`].
    ///
    /// Best-effort and quiet: a draft that cannot be read or removed is left
    /// alone rather than failing the render someone is waiting on.
    pub fn sweep(&self) {
        let Ok(entries) = std::fs::read_dir(&self.drafts) else {
            return;
        };
        let now = SystemTime::now();
        for entry in entries.flatten() {
            let stale = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > DRAFT_TTL);
            if stale {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    /// The draft file for a token, if it is still there.
    pub fn draft_path(&self, token: &str) -> Option<PathBuf> {
        if !is_token(token) {
            return None;
        }
        ["png", "jpg"]
            .iter()
            .map(|ext| self.drafts.join(format!("{token}.{ext}")))
            .find(|p| p.exists())
    }

    /// Throw a draft away. `false` if there was nothing to throw away.
    pub fn discard(&self, token: &str) -> bool {
        match self.draft_path(token) {
            Some(path) => std::fs::remove_file(path).is_ok(),
            None => false,
        }
    }

    /// Move an approved draft into `library_dir` under a name derived from the
    /// source, and return where it landed. The draft is consumed.
    pub fn accept(&self, token: &str, library_dir: &Path, source: &Path) -> Result<PathBuf> {
        let draft = self
            .draft_path(token)
            .ok_or_else(|| Error::not_found("draft", token))?;
        std::fs::create_dir_all(library_dir)
            .map_err(|e| Error::InvalidData(format!("cannot create edits dir: {e}")))?;

        let stem = source
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("photo");
        let ext = draft.extension().and_then(|s| s.to_str()).unwrap_or("jpg");
        // In an encrypted library the name says nothing of the source; the
        // draft is already sealed, and stays so where it lands.
        let named =
            |n: u32| match tessera_core::sealed::name_in(library_dir, &format!("edit {token} {n}"))
            {
                Some(name) => library_dir.join(format!("{name}.{ext}")),
                None if n == 1 => library_dir.join(format!("{stem} (edited).{ext}")),
                None => library_dir.join(format!("{stem} (edited {n}).{ext}")),
            };
        let mut target = named(1);
        let mut n = 2;
        while target.exists() {
            target = named(n);
            n += 1;
        }

        // Rename first (cheap, same filesystem); fall back to copy across
        // devices. Either way the draft is gone afterwards.
        if std::fs::rename(&draft, &target).is_err() {
            std::fs::copy(&draft, &target)
                .map_err(|e| Error::InvalidData(format!("cannot place edit: {e}")))?;
            let _ = std::fs::remove_file(&draft);
        }
        Ok(target)
    }
}

/// A draft's handle: the source and the ops that made it, hashed. Stable, so
/// re-previewing the same edit is free; opaque, so it carries no path.
fn draft_token(source: &Path, ops: &[EditOp]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(source.to_string_lossy().as_bytes());
    hasher.update(serde_json::to_string(ops).unwrap_or_default().as_bytes());
    hasher.finalize().to_hex()[..16].to_string()
}

fn is_token(token: &str) -> bool {
    token.len() == 16 && token.chars().all(|c| c.is_ascii_hexdigit())
}

/// Draw wrapped, centered text with a soft dark band behind it, so a caption
/// stays legible over a bright sky or a dark jacket alike.
fn draw_caption(
    canvas: &mut RgbaImage,
    text: &str,
    position: CaptionPosition,
    size: CaptionSize,
) -> Result<()> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Error::InvalidData("a caption needs some text".into()));
    }
    let font = FontRef::try_from_slice(FONT)
        .map_err(|e| Error::InvalidData(format!("bundled font is unreadable: {e}")))?;

    let (w, h) = canvas.dimensions();
    let short = w.min(h) as f32;
    let px = (short * size.fraction()).max(12.0);
    let scaled = font.as_scaled(PxScale::from(px));
    let line_height = scaled.height() * 1.15;
    let margin = short * 0.04;
    let max_width = w as f32 - margin * 2.0;

    let lines = wrap(text, &scaled, max_width);
    let block_height = line_height * lines.len() as f32;

    let top = match position {
        CaptionPosition::Top => margin,
        CaptionPosition::Center => (h as f32 - block_height) / 2.0,
        CaptionPosition::Bottom => h as f32 - block_height - margin,
    }
    .max(0.0);

    // The band: dark, translucent, and only as tall as the text needs.
    let band_top = (top - line_height * 0.25).max(0.0) as u32;
    let band_bottom = ((top + block_height + line_height * 0.25) as u32).min(h);
    for y in band_top..band_bottom {
        for x in 0..w {
            let px = canvas.get_pixel_mut(x, y);
            let blend = |c: u8| (c as f32 * 0.45) as u8;
            *px = Rgba([blend(px[0]), blend(px[1]), blend(px[2]), px[3]]);
        }
    }

    for (i, line) in lines.iter().enumerate() {
        let line_width = line_width(line, &scaled);
        let mut caret = (w as f32 - line_width) / 2.0;
        let baseline = top + line_height * i as f32 + scaled.ascent();
        let mut previous: Option<Glyph> = None;
        for ch in line.chars() {
            let mut glyph: Glyph = scaled.scaled_glyph(ch);
            if let Some(prev) = previous.take() {
                caret += scaled.kern(prev.id, glyph.id);
            }
            glyph.position = ab_glyph::point(caret, baseline);
            caret += scaled.h_advance(glyph.id);
            previous = Some(glyph.clone());
            let Some(outline) = font.outline_glyph(glyph) else {
                continue;
            };
            let bounds = outline.px_bounds();
            outline.draw(|gx, gy, coverage| {
                let x = gx as i32 + bounds.min.x as i32;
                let y = gy as i32 + bounds.min.y as i32;
                if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
                    return;
                }
                let a = coverage.clamp(0.0, 1.0);
                let px = canvas.get_pixel_mut(x as u32, y as u32);
                let mix = |c: u8| (c as f32 * (1.0 - a) + 255.0 * a) as u8;
                *px = Rgba([mix(px[0]), mix(px[1]), mix(px[2]), px[3]]);
            });
        }
    }
    Ok(())
}

fn line_width<F: Font>(line: &str, scaled: &impl ScaleFont<F>) -> f32 {
    let mut width = 0.0;
    let mut previous = None;
    for ch in line.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(prev) = previous {
            width += scaled.kern(prev, id);
        }
        width += scaled.h_advance(id);
        previous = Some(id);
    }
    width
}

/// Greedy word wrap. A single word longer than the line is left to overflow
/// rather than broken mid-word — captions are human sentences, not columns.
fn wrap<F: Font>(text: &str, scaled: &impl ScaleFont<F>, max_width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if line_width(&candidate, scaled) <= max_width || current.is_empty() {
            current = candidate;
        } else {
            lines.push(std::mem::take(&mut current));
            current = word.to_string();
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Parse the JSON op list an agent (or the GUI) sent.
pub fn parse_ops(value: &serde_json::Value) -> Result<Vec<EditOp>> {
    let ops: Vec<EditOp> = serde_json::from_value(value.clone())
        .map_err(|e| Error::InvalidData(format!("unreadable edit ops: {e}")))?;
    if ops.is_empty() {
        return Err(Error::InvalidData("an edit needs at least one op".into()));
    }
    Ok(ops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GenericImageView, Rgb};

    fn source(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        image::RgbImage::from_pixel(400, 300, Rgb([120, 130, 140]))
            .save(&path)
            .unwrap();
        path
    }

    fn caption(text: &str, position: CaptionPosition, size: CaptionSize) -> Vec<EditOp> {
        vec![EditOp::Caption {
            text: text.to_string(),
            position,
            size,
        }]
    }

    #[test]
    fn rendering_never_touches_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let path = source(dir.path(), "truck.png");
        let before = std::fs::read(&path).unwrap();

        let shop = EditWorkshop::new(dir.path().join("drafts"));
        let preview = shop
            .render(
                &path,
                &caption("hello mom", CaptionPosition::Bottom, CaptionSize::Medium),
            )
            .unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), before, "original changed");
        assert!(preview.path.exists());
        assert_eq!((preview.width, preview.height), (400, 300));
        // The draft differs from the source: something was actually drawn.
        assert_ne!(std::fs::read(&preview.path).unwrap(), before);
    }

    #[test]
    fn the_same_edit_reuses_its_draft_and_a_different_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = source(dir.path(), "a.png");
        let shop = EditWorkshop::new(dir.path().join("drafts"));

        let one = shop
            .render(
                &path,
                &caption("hi", CaptionPosition::Bottom, CaptionSize::Medium),
            )
            .unwrap();
        let again = shop
            .render(
                &path,
                &caption("hi", CaptionPosition::Bottom, CaptionSize::Medium),
            )
            .unwrap();
        assert_eq!(one.token, again.token);

        // "bigger, lower" is a different edit, so a different draft.
        let bigger = shop
            .render(
                &path,
                &caption("hi", CaptionPosition::Bottom, CaptionSize::Large),
            )
            .unwrap();
        assert_ne!(one.token, bigger.token);
        assert_ne!(
            std::fs::read(&one.path).unwrap(),
            std::fs::read(&bigger.path).unwrap()
        );
    }

    #[test]
    fn position_and_size_change_the_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let path = source(dir.path(), "b.png");
        let shop = EditWorkshop::new(dir.path().join("drafts"));

        let bottom = shop
            .render(
                &path,
                &caption("x", CaptionPosition::Bottom, CaptionSize::Medium),
            )
            .unwrap();
        let top = shop
            .render(
                &path,
                &caption("x", CaptionPosition::Top, CaptionSize::Medium),
            )
            .unwrap();
        let bottom_img = image::open(&bottom.path).unwrap();
        let top_img = image::open(&top.path).unwrap();
        // The band darkens wherever the caption sits, and nowhere else.
        let brightness = |img: &DynamicImage, y: u32| img.get_pixel(200, y).0[0] as u32;
        assert!(brightness(&top_img, 10) < brightness(&bottom_img, 10));
        assert!(brightness(&bottom_img, 290) < brightness(&top_img, 290));
    }

    #[test]
    fn drafts_are_accepted_into_the_library_or_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let path = source(dir.path(), "keep.png");
        let shop = EditWorkshop::new(dir.path().join("drafts"));
        let edits = dir.path().join("edits");

        let keep = shop
            .render(
                &path,
                &caption("yes", CaptionPosition::Bottom, CaptionSize::Small),
            )
            .unwrap();
        let landed = shop.accept(&keep.token, &edits, &path).unwrap();
        assert_eq!(landed.file_name().unwrap(), "keep (edited).png");
        assert!(landed.exists());
        // The draft is consumed, and accepting twice is an error, not a copy.
        assert!(!keep.path.exists());
        assert!(shop.accept(&keep.token, &edits, &path).is_err());

        // A second edit of the same photo does not overwrite the first.
        let again = shop
            .render(
                &path,
                &caption("no", CaptionPosition::Top, CaptionSize::Small),
            )
            .unwrap();
        let second = shop.accept(&again.token, &edits, &path).unwrap();
        assert_eq!(second.file_name().unwrap(), "keep (edited 2).png");

        // Discard removes the draft and says whether there was one.
        let doomed = shop
            .render(
                &path,
                &caption("bye", CaptionPosition::Center, CaptionSize::Large),
            )
            .unwrap();
        assert!(shop.discard(&doomed.token));
        assert!(!doomed.path.exists());
        assert!(!shop.discard(&doomed.token));
    }

    #[test]
    fn tokens_are_opaque_handles_not_paths() {
        let dir = tempfile::tempdir().unwrap();
        let shop = EditWorkshop::new(dir.path().join("drafts"));
        // Anything that isn't a 16-hex-digit token resolves to nothing, so a
        // token can never be steered at a file outside the draft directory.
        for bad in ["../../etc/passwd", "a/b", "", "nothex0123456789"] {
            assert!(shop.draft_path(bad).is_none(), "{bad} resolved");
            assert!(!shop.discard(bad));
        }
    }

    #[test]
    fn long_captions_wrap_instead_of_running_off_the_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = source(dir.path(), "wrap.png");
        let shop = EditWorkshop::new(dir.path().join("drafts"));
        let long = "a caption long enough that it cannot possibly fit on one line of this frame";
        let preview = shop
            .render(
                &path,
                &caption(long, CaptionPosition::Bottom, CaptionSize::Medium),
            )
            .unwrap();
        let img = image::open(&preview.path).unwrap();
        // Wrapping makes the band tall: several lines' worth of the frame is
        // darkened, which a single overflowing line could never do.
        let darkened = (0..300)
            .filter(|&y| img.get_pixel(200, y).0[0] < 100)
            .count();
        assert!(darkened > 40, "band covered only {darkened} rows");
    }

    #[test]
    fn abandoned_drafts_are_swept() {
        let dir = tempfile::tempdir().unwrap();
        let path = source(dir.path(), "sweep.png");
        let shop = EditWorkshop::new(dir.path().join("drafts"));

        let abandoned = shop
            .render(
                &path,
                &caption("old", CaptionPosition::Top, CaptionSize::Small),
            )
            .unwrap();
        // Age it past the cutoff: nobody ever decided about this one.
        let old = SystemTime::now() - DRAFT_TTL - Duration::from_secs(60);
        filetime(&abandoned.path, old);

        let fresh = shop
            .render(
                &path,
                &caption("new", CaptionPosition::Top, CaptionSize::Small),
            )
            .unwrap();
        assert!(!abandoned.path.exists(), "stale draft survived");
        assert!(fresh.path.exists(), "fresh draft was swept");
    }

    /// Backdate a file's mtime without pulling in a dependency for it.
    fn filetime(path: &Path, when: SystemTime) {
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(when).unwrap();
    }

    #[test]
    fn empty_edits_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = source(dir.path(), "c.png");
        let shop = EditWorkshop::new(dir.path().join("drafts"));
        assert!(shop.render(&path, &[]).is_err());
        assert!(shop
            .render(
                &path,
                &caption("   ", CaptionPosition::Bottom, CaptionSize::Medium)
            )
            .is_err());
        assert!(parse_ops(&serde_json::json!([])).is_err());
        assert!(parse_ops(&serde_json::json!([{ "op": "sharpen" }])).is_err());
        assert!(parse_ops(&serde_json::json!([{ "op": "caption", "text": "hi" }])).is_ok());
    }
}
