//! Where a photo was taken, taken out of a copy that leaves the computer.
//!
//! A phone writes the exact spot a photo was taken into the file — GPS
//! coordinates to a few metres, often the altitude and direction too. A
//! share tells a peer at most the town (`tessera_share`'s memory levels);
//! the original file must not tell them more. So an original sent to a peer
//! has its location removed, unless the owner chose to keep it.
//!
//! Removed **in place**: every byte that said where is overwritten and the
//! file keeps its length and layout, so the pixels are exactly the
//! original's, nothing is re-encoded, and the offsets a container keeps
//! (HEIC, a RAW, a JPEG's own segments) still point where they did. What is
//! looked at:
//!
//! - **EXIF**, wherever it sits — a JPEG's APP1 segment (and those of the
//!   further images a JPEG may carry), a TIFF-based RAW, a HEIC or AVIF
//!   item, WebP's `EXIF` chunk, PNG's `eXIf` — and a Canon CR3's `CMT4`
//!   box, which is a GPS directory on its own. Its GPS directory is emptied:
//!   every entry and every value zeroed, the count set to none.
//! - **XMP**, the text packet editors and drones write: every property
//!   whose name starts `GPS` (any prefix — `exif:GPSLatitude`,
//!   `drone-dji:GpsLongitude`) is blanked with spaces, which leaves the
//!   XML as valid as it was.
//! - **A video's location** (`©xyz`, in a motion photo's movie) is
//!   blanked the same way.
//!
//! Then the result is read again, and if anything still says where — a
//! layout this does not know — the answer is [`Unsure`], and the caller
//! does not send the file.
//!
//! A file signed with C2PA content credentials that also carries a location
//! stops verifying once the location is removed: the signature covers those
//! bytes. Pictures Tessera makes carry no location in the file, so their
//! credentials are untouched.

use std::ops::Range;

/// What removing the location did.
#[derive(Debug, PartialEq, Eq)]
pub enum Stripped {
    /// Nothing in the file said where; the bytes are as they were.
    Nothing,
    /// The location was removed: these are the bytes to send.
    Removed(Vec<u8>),
}

/// The file says where in a way this cannot remove, or cannot be sure it
/// removed. It should not be sent.
#[derive(Debug, PartialEq, Eq)]
pub struct Unsure(pub String);

impl std::fmt::Display for Unsure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Remove where the photo was taken from `bytes`.
pub fn strip(bytes: &[u8]) -> Result<Stripped, Unsure> {
    let mut out = bytes.to_vec();
    let changed = scrub(&mut out)?;
    // Read again from scratch: what is left must say nothing.
    if let Some(left) = says_where(&out) {
        return Err(Unsure(left));
    }
    Ok(if changed {
        Stripped::Removed(out)
    } else {
        Stripped::Nothing
    })
}

/// Whether `bytes` say where they were taken, as far as this can tell:
/// `Some(what)` names the first place found.
pub fn says_where(bytes: &[u8]) -> Option<String> {
    let mut copy = bytes.to_vec();
    match scrub(&mut copy) {
        Ok(true) => Some("a location in the file".into()),
        Ok(false) => crate::exif::read_exif(bytes)
            .location
            .map(|_| "GPS in the file's EXIF".into()),
        Err(Unsure(why)) => Some(why),
    }
}

/// Blank every location found. `true` when anything was.
fn scrub(buf: &mut [u8]) -> Result<bool, Unsure> {
    let mut changed = false;
    let mut crc_fix: Vec<Range<usize>> = Vec::new();

    // EXIF, wherever it is.
    for (base, gps_only) in tiff_blocks(buf, &mut crc_fix)? {
        changed |= if gps_only {
            let le = byte_order(buf, base).unwrap_or(true);
            let ifd = read_u32(buf, base + 4, le).ok_or_else(|| bad("a CR3 GPS box"))? as usize;
            blank_ifd(buf, base, le, ifd)?
        } else {
            blank_gps(buf, base)?
        };
    }

    // XMP packets.
    let mut at = 0;
    while let Some(start) = find(buf, b"<x:xmpmeta", at).or_else(|| find(buf, b"<x:xapmeta", at)) {
        let end = find(buf, b"</x:xmpmeta>", start)
            .or_else(|| find(buf, b"</x:xapmeta>", start))
            .ok_or_else(|| bad("an XMP packet with no end"))?;
        changed |= blank_xmp(&mut buf[start..end]);
        at = end;
    }

    // A movie's location (a motion photo's video).
    let mut at = 0;
    while let Some(pos) = find(buf, b"\xa9xyz", at) {
        at = pos + 4;
        let Some(size) = pos.checked_sub(4).and_then(|s| read_u32(buf, s, false)) else {
            continue;
        };
        let end = (pos - 4).saturating_add(size as usize).min(buf.len());
        // Two bytes of length, two of language, then the text.
        if end > pos + 8 && buf[pos + 8..end].iter().any(|b| *b != b' ') {
            buf[pos + 8..end].fill(b' ');
            changed = true;
        }
    }
    let mut at = 0;
    while let Some(pos) = find(buf, b"loci", at) {
        at = pos + 4;
        if looks_like_box(buf, pos) {
            return Err(bad("a 3GPP location box"));
        }
    }

    // PNG checks each chunk; those changed are checked again.
    for chunk in crc_fix {
        let crc = crc32fast::hash(&buf[chunk.start - 4..chunk.end]);
        buf[chunk.end..chunk.end + 4].copy_from_slice(&crc.to_be_bytes());
    }
    Ok(changed)
}

fn bad(what: &str) -> Unsure {
    Unsure(format!("{what} this cannot safely remove"))
}

// ---------------------------------------------------------------- finding

/// Where each EXIF block (a TIFF structure) starts, and whether it is a
/// GPS directory on its own (a CR3's `CMT4`). PNG chunks holding EXIF or
/// XMP are added to `crc_fix`, data range only.
fn tiff_blocks(buf: &[u8], crc_fix: &mut Vec<Range<usize>>) -> Result<Vec<(usize, bool)>, Unsure> {
    let mut out: Vec<(usize, bool)> = Vec::new();
    let push = |base: usize, gps_only: bool, out: &mut Vec<(usize, bool)>| {
        if !out.iter().any(|(b, _)| *b == base) {
            out.push((base, gps_only));
        }
    };
    // The whole file is one (TIFF, DNG and most RAWs).
    if byte_order(buf, 0).is_some() {
        push(0, false, &mut out);
    }
    // After an "Exif\0\0" marker: JPEG APP1, HEIC/AVIF items, WebP.
    let mut at = 0;
    while let Some(pos) = find(buf, b"Exif\0\0", at) {
        at = pos + 6;
        if byte_order(buf, pos + 6).is_some() {
            push(pos + 6, false, &mut out);
        }
    }
    // A TIFF header with its first directory right after it, anywhere —
    // a HEIC item written without the marker. Only taken when what follows
    // reads as a real directory (see `blank_gps`).
    for pattern in [&b"II*\0\x08\0\0\0"[..], &b"MM\0*\0\0\0\x08"[..]] {
        let mut at = 1;
        while let Some(pos) = find(buf, pattern, at) {
            at = pos + 1;
            if plausible_ifd(buf, pos, pos + 8) {
                push(pos, false, &mut out);
            }
        }
    }
    // A WebP EXIF chunk, marker or not.
    if buf.len() > 12 && &buf[0..4] == b"RIFF" && &buf[8..12] == b"WEBP" {
        let mut p = 12;
        while p + 8 <= buf.len() {
            let len = u32::from_le_bytes(buf[p + 4..p + 8].try_into().unwrap()) as usize;
            if &buf[p..p + 4] == b"EXIF" && byte_order(buf, p + 8).is_some() {
                push(p + 8, false, &mut out);
            }
            p = p.saturating_add(8 + len + (len & 1));
        }
    }
    // PNG: eXIf holds EXIF; iTXt may hold XMP. Both are checksummed.
    if buf.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut p = 8;
        while p + 12 <= buf.len() {
            let len = u32::from_be_bytes(buf[p..p + 4].try_into().unwrap()) as usize;
            let kind = &buf[p + 4..p + 8];
            let data = p + 8..(p + 8).saturating_add(len);
            if data.end + 4 > buf.len() {
                break;
            }
            if kind == b"eXIf" {
                if byte_order(buf, data.start).is_some() {
                    push(data.start, false, &mut out);
                }
                crc_fix.push(data.clone());
            } else if kind == b"iTXt" && buf[data.clone()].starts_with(b"XML:com.adobe.xmp\0") {
                // keyword, NUL, compression flag.
                if buf.get(data.start + 18) == Some(&1) {
                    return Err(bad("compressed XMP in a PNG"));
                }
                crc_fix.push(data.clone());
            } else if kind == b"zTXt"
                || (kind == b"iTXt"
                    && buf
                        .get(data.start..data.end)
                        .is_some_and(|d| d.windows(4).any(|w| w.eq_ignore_ascii_case(b"gps"))))
            {
                // Compressed text could say anything.
                if kind == b"zTXt" {
                    return Err(bad("compressed text in a PNG"));
                }
                crc_fix.push(data.clone());
            }
            p = data.end + 4;
        }
    }
    // A Canon CR3: its `CMT4` box is the GPS directory, as a TIFF of its own.
    let mut at = 4;
    while let Some(pos) = find(buf, b"CMT4", at) {
        at = pos + 4;
        if looks_like_box(buf, pos) && byte_order(buf, pos + 4).is_some() {
            push(pos + 4, true, &mut out);
        }
    }
    Ok(out)
}

/// An ISO box's type at `pos`: its size, just before, fits in the file.
fn looks_like_box(buf: &[u8], pos: usize) -> bool {
    pos >= 4
        && read_u32(buf, pos - 4, false)
            .is_some_and(|size| size >= 8 && (pos - 4).saturating_add(size as usize) <= buf.len())
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= hay.len() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

// ------------------------------------------------------------------ EXIF

const GPS_IFD: u16 = 0x8825;

/// The byte order of a TIFF header at `at`: `Some(true)` little-endian.
/// Olympus (`IIRO`) and Panasonic (`IIU\0`) RAWs count.
fn byte_order(buf: &[u8], at: usize) -> Option<bool> {
    match buf.get(at..at + 4)? {
        [b'I', b'I', 0x2A, 0] | [b'I', b'I', b'R', b'O'] | [b'I', b'I', b'U', 0] => Some(true),
        [b'M', b'M', 0, 0x2A] => Some(false),
        _ => None,
    }
}

fn read_u16(buf: &[u8], at: usize, le: bool) -> Option<u16> {
    let b: [u8; 2] = buf.get(at..at.checked_add(2)?)?.try_into().ok()?;
    Some(if le {
        u16::from_le_bytes(b)
    } else {
        u16::from_be_bytes(b)
    })
}

fn read_u32(buf: &[u8], at: usize, le: bool) -> Option<u32> {
    let b: [u8; 4] = buf.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(if le {
        u32::from_le_bytes(b)
    } else {
        u32::from_be_bytes(b)
    })
}

fn type_size(kind: u16) -> Option<usize> {
    Some(match kind {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        _ => return None,
    })
}

/// Whether a directory at `ifd` (absolute) reads as one: a sane count and
/// entries of known types.
fn plausible_ifd(buf: &[u8], base: usize, ifd: usize) -> bool {
    let Some(le) = byte_order(buf, base) else {
        return false;
    };
    let Some(n) = read_u16(buf, ifd, le) else {
        return false;
    };
    if n == 0 || n > 512 || ifd + 2 + 12 * n as usize + 4 > buf.len() {
        return false;
    }
    (0..n as usize)
        .all(|i| read_u16(buf, ifd + 2 + 12 * i + 2, le).is_some_and(|t| type_size(t).is_some()))
}

/// Empty the GPS directory of the TIFF at `base`, in IFD0 and any
/// directory chained after it. `true` when one had entries.
fn blank_gps(buf: &mut [u8], base: usize) -> Result<bool, Unsure> {
    let Some(le) = byte_order(buf, base) else {
        return Ok(false);
    };
    let mut changed = false;
    let mut ifd = read_u32(buf, base + 4, le).unwrap_or(0) as usize;
    let mut seen = 0;
    while ifd != 0 && seen < 4 {
        seen += 1;
        let at = base.saturating_add(ifd);
        if !plausible_ifd(buf, base, at) {
            break;
        }
        let n = read_u16(buf, at, le).unwrap_or(0) as usize;
        for i in 0..n {
            let entry = at + 2 + 12 * i;
            if read_u16(buf, entry, le) == Some(GPS_IFD) {
                let gps = read_u32(buf, entry + 8, le).unwrap_or(0) as usize;
                if gps != 0 {
                    changed |= blank_ifd(buf, base, le, gps)?;
                }
            }
        }
        ifd = read_u32(buf, at + 2 + 12 * n, le).unwrap_or(0) as usize;
    }
    Ok(changed)
}

/// Zero every value of the directory at `ifd` (relative to `base`) and
/// every entry, and say it has none. `true` when it had any.
fn blank_ifd(buf: &mut [u8], base: usize, le: bool, ifd: usize) -> Result<bool, Unsure> {
    let at = base
        .checked_add(ifd)
        .ok_or_else(|| bad("a GPS directory"))?;
    let n = read_u16(buf, at, le).ok_or_else(|| bad("a GPS directory"))? as usize;
    if n == 0 {
        return Ok(false);
    }
    let entries_end = at + 2 + 12 * n;
    if entries_end + 4 > buf.len() {
        return Err(bad("a GPS directory past the end of the file"));
    }
    for i in 0..n {
        let entry = at + 2 + 12 * i;
        let kind = read_u16(buf, entry + 2, le).unwrap_or(0);
        let count = read_u32(buf, entry + 4, le).unwrap_or(0) as usize;
        let size = type_size(kind)
            .and_then(|s| s.checked_mul(count))
            .ok_or_else(|| bad("a GPS entry of a type"))?;
        if size > 4 {
            let value = base
                .checked_add(read_u32(buf, entry + 8, le).unwrap_or(0) as usize)
                .ok_or_else(|| bad("a GPS value"))?;
            let end = value.checked_add(size).ok_or_else(|| bad("a GPS value"))?;
            if end > buf.len() {
                return Err(bad("a GPS value past the end of the file"));
            }
            buf[value..end].fill(0);
        }
    }
    // No entries, and no directory after it.
    buf[at + 2..entries_end + 4].fill(0);
    buf[at..at + 2].fill(0);
    Ok(true)
}

// ------------------------------------------------------------------- XMP

/// Blank, with spaces, every property in an XMP packet whose name starts
/// `GPS` — as an attribute (`exif:GPSLatitude="…"`) or an element
/// (`<exif:GPSLatitude>…</exif:GPSLatitude>`). `true` when any was.
fn blank_xmp(xmp: &mut [u8]) -> bool {
    let mut changed = false;
    let mut i = 0;
    while i + 4 < xmp.len() {
        // A qualified name: prefix ':' local, the local starting "gps".
        if xmp[i] == b':' && xmp[i + 1..i + 4].eq_ignore_ascii_case(b"gps") {
            let mut start = i;
            while start > 0 && is_name(xmp[start - 1]) {
                start -= 1;
            }
            let mut end = i + 1;
            while end < xmp.len() && is_name(xmp[end]) {
                end += 1;
            }
            let name = xmp[start..end].to_vec();
            if start > 0 && xmp[start - 1] == b'<' {
                // An element: blank through its closing tag (or itself, if
                // it closes itself).
                let open = start - 1;
                let mut close = name.clone();
                close.splice(0..0, *b"</");
                close.push(b'>');
                let stop = match find(xmp, &close, end) {
                    Some(p) => p + close.len(),
                    None => match find(xmp, b"/>", end) {
                        Some(p) => p + 2,
                        None => {
                            i = end;
                            continue;
                        }
                    },
                };
                xmp[open..stop].fill(b' ');
                changed = true;
                i = stop;
                continue;
            }
            // An attribute: name, '=', a quoted value.
            let mut p = end;
            while p < xmp.len() && xmp[p].is_ascii_whitespace() {
                p += 1;
            }
            if p < xmp.len() && xmp[p] == b'=' {
                p += 1;
                while p < xmp.len() && xmp[p].is_ascii_whitespace() {
                    p += 1;
                }
                if p < xmp.len() && (xmp[p] == b'"' || xmp[p] == b'\'') {
                    let quote = xmp[p];
                    if let Some(q) = xmp[p + 1..].iter().position(|b| *b == quote) {
                        let stop = p + 1 + q + 1;
                        xmp[start..stop].fill(b' ');
                        changed = true;
                        i = stop;
                        continue;
                    }
                }
            }
            i = end;
            continue;
        }
        i += 1;
    }
    changed
}

fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.'
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A little-endian EXIF block (from its TIFF header) with an
    /// orientation in IFD0 and a GPS directory: latitude N 34°1'10",
    /// longitude W 118°29'28".
    fn exif_with_gps() -> Vec<u8> {
        let mut t = Vec::new();
        t.extend_from_slice(b"II*\0");
        t.extend_from_slice(&8u32.to_le_bytes());
        // IFD0 at 8: two entries.
        t.extend_from_slice(&2u16.to_le_bytes());
        // Orientation = 6 (SHORT, inline).
        t.extend_from_slice(&0x0112u16.to_le_bytes());
        t.extend_from_slice(&3u16.to_le_bytes());
        t.extend_from_slice(&1u32.to_le_bytes());
        t.extend_from_slice(&6u32.to_le_bytes());
        // GPS pointer -> 38.
        t.extend_from_slice(&GPS_IFD.to_le_bytes());
        t.extend_from_slice(&4u16.to_le_bytes());
        t.extend_from_slice(&1u32.to_le_bytes());
        t.extend_from_slice(&38u32.to_le_bytes());
        t.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
        assert_eq!(t.len(), 38);
        // GPS IFD at 38: four entries, values after (38 + 2 + 48 + 4 = 92).
        t.extend_from_slice(&4u16.to_le_bytes());
        let entry = |t: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
            t.extend_from_slice(&tag.to_le_bytes());
            t.extend_from_slice(&kind.to_le_bytes());
            t.extend_from_slice(&count.to_le_bytes());
            t.extend_from_slice(&value.to_le_bytes());
        };
        entry(&mut t, 1, 2, 2, u32::from_le_bytes(*b"N\0\0\0")); // GPSLatitudeRef
        entry(&mut t, 2, 5, 3, 92); // GPSLatitude
        entry(&mut t, 3, 2, 2, u32::from_le_bytes(*b"W\0\0\0")); // GPSLongitudeRef
        entry(&mut t, 4, 5, 3, 116); // GPSLongitude
        t.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(t.len(), 92);
        for (n, d) in [(34u32, 1u32), (1, 1), (10, 1), (118, 1), (29, 1), (28, 1)] {
            t.extend_from_slice(&n.to_le_bytes());
            t.extend_from_slice(&d.to_le_bytes());
        }
        t
    }

    fn jpeg_with(exif: &[u8], xmp: Option<&str>) -> Vec<u8> {
        let img =
            image::RgbImage::from_fn(32, 24, |x, y| image::Rgb([x as u8 * 7, y as u8 * 9, 90]));
        let mut plain = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut plain, image::ImageFormat::Jpeg)
            .unwrap();
        let plain = plain.into_inner();
        let mut out = plain[..2].to_vec();
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(exif);
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
        if let Some(xmp) = xmp {
            let mut seg = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
            seg.extend_from_slice(xmp.as_bytes());
            out.extend_from_slice(&[0xFF, 0xE1]);
            out.extend_from_slice(&((seg.len() + 2) as u16).to_be_bytes());
            out.extend_from_slice(&seg);
        }
        out.extend_from_slice(&plain[2..]);
        out
    }

    const XMP: &str = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:exif="http://ns.adobe.com/exif/1.0/" xmlns:drone-dji="http://www.dji.com/drone-dji/1.0/" exif:GPSLatitude="34,1.17N" drone-dji:GpsLongitude='-118.4912' xmp:Rating="5"><exif:GPSAltitude>12/1</exif:GPSAltitude><dc:title>Lake</dc:title></rdf:Description></rdf:RDF></x:xmpmeta>"#;

    #[test]
    fn a_jpeg_loses_its_location_and_keeps_everything_else() {
        let jpeg = jpeg_with(&exif_with_gps(), Some(XMP));
        assert!(crate::exif::read_exif(&jpeg).location.is_some());
        assert!(says_where(&jpeg).is_some());

        let Stripped::Removed(out) = strip(&jpeg).unwrap() else {
            panic!("nothing removed");
        };
        assert_eq!(out.len(), jpeg.len(), "nothing moved");
        assert!(crate::exif::read_exif(&out).location.is_none());
        assert!(says_where(&out).is_none());
        let text = String::from_utf8_lossy(&out);
        assert!(
            !text.contains("34,1.17N") && !text.contains("-118.4912") && !text.contains("12/1")
        );
        assert!(text.contains(r#"xmp:Rating="5""#) && text.contains("<dc:title>Lake</dc:title>"));
        // The pixels are the original's, and the orientation stays.
        let before = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        let after = image::load_from_memory(&out).unwrap().to_rgb8();
        assert_eq!(before.as_raw(), after.as_raw());
        assert_eq!(
            crate::decode::from_bytes(std::path::Path::new("a.jpg"), &out)
                .unwrap()
                .width(),
            24,
            "still turned by its orientation"
        );
    }

    #[test]
    fn a_photo_that_says_nothing_is_left_as_it_is() {
        let img = image::RgbImage::from_fn(8, 8, |_, _| image::Rgb([1, 2, 3]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        assert_eq!(strip(png.get_ref()).unwrap(), Stripped::Nothing);
        let mut no_gps = exif_with_gps();
        no_gps[8..10].copy_from_slice(&1u16.to_le_bytes()); // IFD0: orientation only
        let jpeg = jpeg_with(&no_gps, None);
        assert_eq!(strip(&jpeg).unwrap(), Stripped::Nothing);
    }

    #[test]
    fn a_raw_or_tiff_loses_its_location_too() {
        let mut tiff = exif_with_gps();
        tiff.extend_from_slice(&[0u8; 64]);
        let Stripped::Removed(out) = strip(&tiff).unwrap() else {
            panic!("nothing removed");
        };
        assert_eq!(
            read_u16(&out, 38, true),
            Some(0),
            "the GPS directory is empty"
        );
        assert!(out[92..140].iter().all(|b| *b == 0), "its values are gone");
        assert_eq!(read_u16(&out, 8 + 2 + 8, true), Some(6), "orientation kept");
    }

    #[test]
    fn a_heic_item_without_its_marker_is_found() {
        // Some bytes of a container, then the EXIF item.
        let mut heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic".to_vec();
        heic.extend_from_slice(&[0u8; 40]);
        let base = heic.len();
        heic.extend_from_slice(&exif_with_gps());
        let Stripped::Removed(out) = strip(&heic).unwrap() else {
            panic!("nothing removed");
        };
        assert_eq!(read_u16(&out, base + 38, true), Some(0));
    }

    #[test]
    fn a_png_with_exif_loses_its_location_and_stays_valid() {
        let img = image::RgbImage::from_fn(8, 8, |x, _| image::Rgb([x as u8, 2, 3]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        // eXIf right after IHDR (8 + 25).
        let exif = exif_with_gps();
        let mut chunk = (exif.len() as u32).to_be_bytes().to_vec();
        chunk.extend_from_slice(b"eXIf");
        chunk.extend_from_slice(&exif);
        chunk.extend_from_slice(&crc32fast::hash(&chunk[4..]).to_be_bytes());
        let mut with = png[..33].to_vec();
        with.extend_from_slice(&chunk);
        with.extend_from_slice(&png[33..]);
        let Stripped::Removed(out) = strip(&with).unwrap() else {
            panic!("nothing removed");
        };
        // The checksum was redone: the PNG still decodes.
        assert!(image::load_from_memory(&out).is_ok());
        let end = 33 + 8 + exif.len();
        let crc = u32::from_be_bytes(out[end..end + 4].try_into().unwrap());
        assert_eq!(crc, crc32fast::hash(&out[33 + 4..end]));
    }

    #[test]
    fn a_motion_photos_movie_loses_its_location() {
        let mut jpeg = jpeg_with(&exif_with_gps(), None);
        let text = b"+34.0195-118.4912/";
        let size = (4 + 4 + 4 + text.len()) as u32;
        jpeg.extend_from_slice(&size.to_be_bytes());
        jpeg.extend_from_slice(b"\xa9xyz");
        jpeg.extend_from_slice(&(text.len() as u16).to_be_bytes());
        jpeg.extend_from_slice(&0x15c7u16.to_be_bytes());
        jpeg.extend_from_slice(text);
        let Stripped::Removed(out) = strip(&jpeg).unwrap() else {
            panic!("nothing removed");
        };
        assert!(!out.windows(text.len()).any(|w| w == text));
    }

    #[test]
    fn what_cannot_be_read_safely_is_refused() {
        let mut tiff = exif_with_gps();
        // The latitude's value points past the end of the file.
        tiff[40 + 12 + 8..40 + 12 + 12].copy_from_slice(&5000u32.to_le_bytes());
        assert!(strip(&tiff).is_err());
    }
}
