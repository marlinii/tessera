//! One place where files become pixels.
//!
//! Every part of Tessera that looks at an image — ingest, and each enrichment
//! pass — comes through here. That is the point: when a format is added, it is
//! added once. Before this existed, `image::open` was called from five places,
//! so teaching ingest about a new format would have produced photos with
//! dimensions but no text, no tags and no quality.
//!
//! ## Camera RAW
//!
//! A RAW file is sensor data, and turning that into a picture means
//! demosaicing, white balance and a colour pipeline — a different program.
//! What every camera also writes into the file is a **full JPEG preview of
//! its own rendering**, which is the photo the photographer actually saw on
//! the back of the camera. Tessera reads that.
//!
//! So a RAW is a first-class photo here: searchable, taggable, thumbnailed.
//! The RAW itself is never rewritten — it stays the original, and the preview
//! is only how we look at it.
//!
//! ## Which way is up
//!
//! Phones almost never rotate pixels — they leave the frame as the sensor
//! read it and write an EXIF tag saying how to turn it. Ignoring that tag
//! means the whole library is sideways: thumbnails, the grid, and every pass.
//! It is not only cosmetic. A real field library turned up 28,595 lines of
//! OCR gibberish, mean length two characters, because the text it was reading
//! ran vertically down the frame. Orientation is applied here, once, so that
//! nothing downstream has to think about it.
//!
//! ## When a file cannot be read at all
//!
//! [`DECODER_VERSION`] is what makes that recoverable. A file this version
//! cannot decode is recorded as such and stops being retried; when the decoder
//! learns a new format the version moves, those records go stale, and every
//! file that was unreadable is simply picked up again — no re-import, no
//! rescan, nothing for the owner to do.

use std::path::Path;

use image::metadata::Orientation;
use image::DynamicImage;
use tessera_core::{Error, Result};

/// What this build can decode. **Bump it whenever a format is added or a
/// decoder is fixed**: files previously recorded as unreadable are re-tried
/// automatically, which is the whole reason the number exists.
pub const DECODER_VERSION: i64 = 2;

/// Extensions whose pixels live behind a RAW container.
const RAW_EXTS: &[&str] = &[
    "cr2", "cr3", "nef", "nrw", "arw", "srf", "sr2", "dng", "raf", "orf", "rw2", "pef", "srw",
    "raw", "rwl", "3fr", "iiq",
];

/// How many embedded-JPEG candidates are worth actually decoding. A RAW holds
/// several — a thumbnail, one or more previews, and the sensor data itself,
/// which carries JPEG markers but is not a JPEG anyone can display.
const MAX_CANDIDATES: usize = 6;

/// Whether a path looks like a camera RAW file.
pub fn is_raw(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .is_some_and(|e| RAW_EXTS.contains(&e.as_str()))
}

/// Read and decode a file — opened first, if it is one the library keeps
/// sealed (`tessera_core::sealed`).
pub fn open(path: &Path) -> Result<DynamicImage> {
    let bytes = tessera_core::sealed::read(path)
        .map_err(|e| Error::InvalidData(format!("cannot read {}: {e}", path.display())))?;
    from_bytes(path, &bytes)
}

/// Decode bytes already in hand, using `path` only to recognize the format.
pub fn from_bytes(path: &Path, bytes: &[u8]) -> Result<DynamicImage> {
    let mut image = decode_pixels(path, bytes)?;
    // The camera said which way is up; honour it here so nothing downstream
    // has to. A rotated frame is not a display detail — it is the difference
    // between reading a sign and reading noise.
    if let Some(orientation) = exif_orientation(bytes) {
        image.apply_orientation(orientation);
    }
    Ok(image)
}

fn decode_pixels(path: &Path, bytes: &[u8]) -> Result<DynamicImage> {
    // A RAW goes straight to its preview: the container is often TIFF, so an
    // ordinary decoder may "succeed" and hand back the sensor mosaic, which
    // looks nothing like the photograph.
    if is_raw(path) {
        return embedded_preview(bytes).ok_or_else(|| {
            Error::InvalidData(format!(
                "{}: no readable preview in this RAW file",
                name(path)
            ))
        });
    }

    if let Ok(image) = image::load_from_memory(bytes) {
        return Ok(image);
    }

    // Not a format the decoder knows — but containers of all kinds carry a
    // JPEG preview, so it is worth one look before giving up.
    embedded_preview(bytes)
        .ok_or_else(|| Error::InvalidData(format!("{}: unsupported or corrupt image", name(path))))
}

/// The EXIF orientation of a file, if it has one.
///
/// Read straight from the bytes rather than from the parsed EXIF facts: decode
/// runs in places that never look at metadata, and a photo being upright is
/// not metadata.
fn exif_orientation(bytes: &[u8]) -> Option<Orientation> {
    let mut cursor = std::io::Cursor::new(bytes);
    let exif = kexif::Reader::new().read_from_container(&mut cursor).ok()?;
    let field = exif.get_field(kexif::Tag::Orientation, kexif::In::PRIMARY)?;
    Orientation::from_exif(field.value.get_uint(0)? as u8)
}

fn name(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string()
}

/// Find the largest embedded JPEG that actually decodes.
///
/// Scanning for markers rather than walking the container's index sounds
/// crude, and it is — but it works across every RAW layout without a parser
/// per manufacturer, and the "does it decode" check is what keeps it honest:
/// a truncated span or a lossless-JPEG sensor blob simply fails and the next
/// candidate is tried.
pub fn embedded_preview(bytes: &[u8]) -> Option<DynamicImage> {
    let mut candidates = jpeg_spans(bytes);
    // Try the longest byte spans first — a rough guide to which holds the
    // biggest picture, and a way to bound how much decoding this costs.
    candidates.sort_by_key(|(start, end)| std::cmp::Reverse(end - start));
    candidates
        .into_iter()
        .take(MAX_CANDIDATES)
        .filter_map(|(start, end)| image::load_from_memory(&bytes[start..end]).ok())
        // …but choose by the size of the *picture*, not the size of the span.
        // A JPEG decoder stops at the end marker and ignores whatever follows,
        // so the longest span in a RAW usually decodes to the 160×120
        // thumbnail that happens to sit first in the file.
        .max_by_key(|image| u64::from(image.width()) * u64::from(image.height()))
}

/// Every plausible `SOI..EOI` span in the buffer.
///
/// JPEGs nest — a preview carries its own thumbnail in its EXIF — so a span is
/// not simply "each start to the next end". Every start is paired with the
/// ends that follow it, and the decoder settles which pairing was real.
fn jpeg_spans(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] != 0xFF {
            continue;
        }
        match bytes[i + 1] {
            // A start marker is `FF D8 FF`: the third byte keeps a stray
            // `FF D8` inside compressed data from looking like an image.
            0xD8 if bytes.get(i + 2) == Some(&0xFF) => starts.push(i),
            0xD9 => ends.push(i + 2),
            _ => {}
        }
    }

    let mut spans = Vec::new();
    for &start in starts.iter().take(16) {
        for &end in ends.iter().rev().take(4) {
            if end > start + 4 {
                spans.push((start, end));
            }
        }
    }
    spans.sort_unstable();
    spans.dedup();
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn jpeg(width: u32, height: u32, shade: u8) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(RgbImage::from_pixel(width, height, Rgb([shade, 40, 90])))
            .write_to(&mut out, image::ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    /// A stand-in for a camera RAW: a TIFF-ish header, a small thumbnail, a
    /// large preview, and a block of "sensor data" carrying stray JPEG markers
    /// — the shape that makes naive marker-scanning go wrong.
    fn fake_raw(preview: &[u8], thumbnail: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&[0x49, 0x49, 0x2A, 0x00, 0x10, 0x00, 0x00, 0x00]);
        out.extend_from_slice(&[0u8; 64]);
        out.extend_from_slice(thumbnail);
        out.extend_from_slice(&[0xAB; 128]);
        out.extend_from_slice(preview);
        // Lossless-JPEG sensor data: starts like a JPEG, decodes as nothing.
        out.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xC3]);
        out.extend_from_slice(&[0x5A; 4096]);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    #[test]
    fn a_raw_file_is_read_through_its_largest_preview() {
        let preview = jpeg(320, 240, 200);
        let thumbnail = jpeg(64, 48, 80);
        let raw = fake_raw(&preview, &thumbnail);

        let decoded = from_bytes(Path::new("/photos/IMG_1234.CR2"), &raw).unwrap();
        // The preview, not the thumbnail beside it and not the sensor blob.
        assert_eq!((decoded.width(), decoded.height()), (320, 240));
    }

    #[test]
    fn raw_extensions_are_recognized_whatever_their_case() {
        assert!(is_raw(Path::new("/x/a.cr2")));
        assert!(is_raw(Path::new("/x/A.NEF")));
        assert!(is_raw(Path::new("/x/b.dng")));
        assert!(!is_raw(Path::new("/x/c.jpg")));
        assert!(!is_raw(Path::new("/x/d")));
    }

    /// A JPEG carrying `Orientation = 6` (rotate 90° clockwise), the way
    /// every phone in the test library writes them.
    fn rotated_jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut pixels = RgbImage::new(width, height);
        // A gradient, so a rotation is visible in the pixel values and not
        // only in the dimensions.
        for (x, _y, px) in pixels.enumerate_pixels_mut() {
            *px = Rgb([(x * 255 / width.max(1)) as u8, 10, 20]);
        }
        let mut jpeg = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(pixels)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let jpeg = jpeg.into_inner();

        // Splice a minimal EXIF APP1 segment carrying only Orientation = 6.
        let mut exif = Vec::new();
        exif.extend_from_slice(b"Exif\0\0");
        exif.extend_from_slice(b"II*\0\x08\0\0\0"); // little-endian TIFF header
        exif.extend_from_slice(&1u16.to_le_bytes()); // one entry
        exif.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation
        exif.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        exif.extend_from_slice(&1u32.to_le_bytes()); // count
        exif.extend_from_slice(&6u16.to_le_bytes()); // value: rotate 90° CW
        exif.extend_from_slice(&0u16.to_le_bytes()); // padding
        exif.extend_from_slice(&0u32.to_le_bytes()); // no next IFD

        let mut out = Vec::new();
        out.extend_from_slice(&jpeg[..2]); // SOI
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&exif);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    #[test]
    fn a_photo_is_turned_the_way_the_camera_said_it_should_be() {
        // Phones leave the frame as the sensor read it and write a tag saying
        // which way is up. A library that ignores the tag is a library that is
        // sideways — in the grid, and to every pass that reads pixels.
        let landscape = rotated_jpeg(400, 200);
        let decoded = from_bytes(Path::new("/x/IMG_0001.jpg"), &landscape).unwrap();
        assert_eq!(
            (decoded.width(), decoded.height()),
            (200, 400),
            "a 90° orientation tag must be applied, not ignored"
        );
    }

    #[test]
    fn ordinary_formats_still_take_the_ordinary_path() {
        let png = {
            let mut out = std::io::Cursor::new(Vec::new());
            DynamicImage::ImageRgb8(RgbImage::from_pixel(8, 8, Rgb([10, 20, 30])))
                .write_to(&mut out, image::ImageFormat::Png)
                .unwrap();
            out.into_inner()
        };
        let decoded = from_bytes(Path::new("/x/a.png"), &png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (8, 8));
    }

    #[test]
    fn a_file_that_cannot_be_read_says_so_by_name() {
        let err = from_bytes(Path::new("/x/iphone.heic"), b"not an image at all").unwrap_err();
        assert!(err.to_string().contains("iphone.heic"), "{err}");

        let err =
            from_bytes(Path::new("/x/broken.cr2"), b"\x49\x49\x2a\x00 nothing here").unwrap_err();
        assert!(err.to_string().contains("broken.cr2"), "{err}");
        assert!(err.to_string().contains("RAW"), "{err}");
    }

    #[test]
    fn an_undecodable_candidate_falls_through_to_one_that_works() {
        // The first span is the shape of a JPEG and none of the substance —
        // which is what a RAW's lossless-JPEG sensor data looks like from the
        // outside. The real preview is smaller and later.
        let good = jpeg(200, 150, 120);
        let mut raw = Vec::new();
        raw.extend_from_slice(&[0x49, 0x49, 0x2A, 0x00]);
        raw.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xC3]);
        raw.extend_from_slice(&[0x5A; 8192]);
        raw.extend_from_slice(&[0xFF, 0xD9]);
        raw.extend_from_slice(&good);

        let decoded = from_bytes(Path::new("/x/IMG.ARW"), &raw).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (200, 150));
    }
}
