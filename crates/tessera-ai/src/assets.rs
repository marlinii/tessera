//! Asset identifiers read out of a photo (spec §6 — "serial numbers and
//! equipment tags", and the entity resolution of Pass 4).
//!
//! A field photo usually carries the identity of the thing it is a photo *of*:
//! a pole tag, an index number stencilled on by the crew, a serial plate, a
//! span number. Once that is a fact rather than a line of loose text, "every
//! photo of pole 4471" stops being a search over prose and becomes a thing the
//! library knows — one asset, however many visits.
//!
//! **Only labelled identifiers count.** A number introduced by a word — "index
//! number 333", "POLE 12" — is something a person wrote down; a bare
//! letters-and-digits token is only a token. That distinction was measured,
//! not assumed. Against 831 real field photos, checked against the index the
//! capture app had written into each filename, the labelled rule was 95%
//! correct (435 right, 24 wrong); the bare-token rule produced 238 assets that
//! do not exist — `AAAU4`, `AFIG10850`, `ASSEMBLY7`, `ASWO7211049` — misread
//! foliage and map labels given identities and photo counts.
//!
//! So a tag with no label is not read. A library with hundreds of invented
//! assets is worse than one that misses some, and the way to catch an
//! unlabelled tag is better recognition, not a looser guess.
//!
//! ## What an identifier is worth
//!
//! Exactly as much as the recognition behind it. On that same library the
//! parser read one identifier per photo and never two, so nothing here is
//! ambiguous — but 6% of the numbers were misread by the recogniser (a 213
//! seen as a 273), and an asset assembled from them carries that error: a
//! pole's photo set can contain a frame belonging to another pole. That is a
//! property of reading numbers off photographs, not of this parser, and it is
//! why corrections (spec §6, Design Law 10) exist.

use std::collections::BTreeSet;

/// Words that introduce an identifier. A bare number is a street address, a
/// year, or noise; a number with one of these in front of it is a name.
const LABELS: &[(&str, &str)] = &[
    ("index number", "index"),
    ("index no", "index"),
    ("index", "index"),
    ("pole number", "pole"),
    ("pole no", "pole"),
    ("pole", "pole"),
    ("span", "span"),
    ("serial number", "serial"),
    ("serial no", "serial"),
    ("serial", "serial"),
    ("asset", "asset"),
    ("tag", "tag"),
    ("circuit", "circuit"),
    ("transformer", "transformer"),
    ("meter", "meter"),
];

/// Longest a number may be and still be an identifier. Beyond this it is a
/// coordinate, a phone number, or a misread run of digits.
const MAX_DIGITS: usize = 7;

/// One identifier found on a photo.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct AssetId {
    /// What kind of thing it names: `index`, `pole`, `serial`, `tag`…
    pub kind: String,
    /// The identifier itself, normalized — `"4471"`, `"TX-4471"`.
    pub value: String,
}

impl AssetId {
    /// How the library labels this asset: `"pole 4471"`.
    pub fn label(&self) -> String {
        format!("{} {}", self.kind, self.value)
    }

    /// Read a label back into an identifier — the inverse of [`label`].
    ///
    /// This is how the owner's word gets in. A correction names an asset the
    /// way the interface shows it ("pole 4471"), and a bare name with no kind
    /// in front of it is taken as an `asset`, because someone typing "4471"
    /// means the thing called 4471, not nothing.
    ///
    /// [`label`]: AssetId::label
    pub fn parse(label: &str) -> Option<Self> {
        let label = label.trim();
        if label.is_empty() {
            return None;
        }
        match label.split_once(char::is_whitespace) {
            Some((kind, value)) if !value.trim().is_empty() => Some(Self {
                kind: kind.to_lowercase(),
                value: value.trim().to_uppercase(),
            }),
            _ => Some(Self {
                kind: "asset".to_string(),
                value: label.to_uppercase(),
            }),
        }
    }
}

/// Names a camera gives a file: a counter, not an identity.
///
/// `TC_01412`, `IMG_9107`, `DSC_0042`. Every photo gets a different one, so
/// reading them as identifiers would give every photo its own private asset —
/// 940 of them in the real library, none of which name anything.
/// A single letter is not on this list: `P-12345` is far more likely to be
/// somebody's scheme than a Panasonic counter.
/// Generic words belong here too: an export named `image_00123` or
/// `screenshot_4` is a counter with a noun in front of it, and a library full
/// of those would otherwise get one "asset" per photo.
const CAMERA_COUNTERS: &[&str] = &[
    "img",
    "dsc",
    "dscn",
    "pxl",
    "tc",
    "mvi",
    "gopr",
    "photo",
    "image",
    "picture",
    "pic",
    "screenshot",
    "scan",
    "export",
    "download",
];

/// What a file's name says the photo is of, when the name is a name.
///
/// A filename is a different kind of evidence from recognized text, and a
/// better one: nobody misread it. A crew filing `NJUNS-7005116_Pre.jpg` and
/// `NJUNS-7005116_Post.jpg` has said, in the only place the capture app let
/// them, that these two photographs are the same job before and after — and
/// until this existed the library put them on two different poles, or on none.
///
/// What is refused matters as much as what is read. Measured against the real
/// library (1,899 photos):
///
/// * **Camera counters** — 940 photos named `TC_01412` and the like. A
///   counter is unique per photo, so reading it would invent 940 assets.
/// * **The capture app's own names** — `MAW_243_20260628_132305`, where the
///   identity is the index number and the rest is a timestamp. The overlay
///   burnt into those photos already carries it, read properly.
/// * **Names with no number in them at all** — `scan`, `photo`, `front`.
///
/// What is left — 670 photos across ticket and work-order schemes — is named
/// deliberately, by a person or by the system that issued the work.
pub fn from_filename(file_name: &str) -> Option<AssetId> {
    let stem = file_name.rsplit_once('.').map_or(file_name, |(s, _)| s);
    // A copy Tessera made of a photo is named after it — "… (edited)",
    // "… (edited 2)" — and is a picture of the same thing: the name
    // underneath is the one to read. Left on, the suffix turned the capture
    // app's own counter into a ticket nobody issued.
    let stem = strip_edited(stem);
    // A state suffix says which half of a before/after this is; the identity
    // is what remains, which is how the two halves find each other.
    let stem = strip_suffix_ci(stem, &["pre", "post", "before", "after"]).unwrap_or(stem);
    // One trailing sequence number, and one only: "-1.2" is the second photo
    // of job "-1", not of job "".
    let stem = strip_sequence(stem);
    let value = normalize_ticket(stem);

    if value.len() < 4 || value.chars().count() > 40 {
        return None;
    }
    if !value.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if is_camera_counter(&value) || is_capture_app_name(&value) {
        return None;
    }
    Some(AssetId {
        kind: "ticket".to_string(),
        value,
    })
}

/// Trim the ` (edited)` / ` (edited 3)` Tessera adds to what it makes.
fn strip_edited(stem: &str) -> &str {
    let Some(at) = stem.rfind(" (edited") else {
        return stem;
    };
    let tail = &stem[at + " (edited".len()..];
    let numbered = tail.strip_suffix(')').is_some_and(|n| {
        n.is_empty()
            || n.strip_prefix(' ')
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    });
    if numbered {
        &stem[..at]
    } else {
        stem
    }
}

/// Trim one `_pre` / `-post` / `.after` from the end, case-insensitively.
fn strip_suffix_ci<'a>(stem: &'a str, words: &[&str]) -> Option<&'a str> {
    let lower = stem.to_lowercase();
    for word in words {
        for sep in ['_', '-', '.', ' '] {
            let tail = format!("{sep}{word}");
            if lower.ends_with(&tail) {
                return Some(&stem[..stem.len() - tail.len()]);
            }
        }
    }
    None
}

/// Trim a trailing `.1`, `-2`, `_03` — the "third photo of" marker.
fn strip_sequence(stem: &str) -> &str {
    let trimmed = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    if trimmed.len() == stem.len() || stem.len() - trimmed.len() > 2 {
        return stem;
    }
    match trimmed.chars().last() {
        Some('.') | Some('-') | Some('_') => &stem[..trimmed.len() - 1],
        _ => stem,
    }
}

/// One spelling for one ticket: upper case, and no spaces around separators,
/// so `A0501PR - TWC - 2025` and `A0501PR-TWC-2025` are the same job.
fn normalize_ticket(stem: &str) -> String {
    let collapsed: String = stem.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .replace(" - ", "-")
        .replace(" -", "-")
        .replace("- ", "-")
        .trim_matches(|c: char| c == '-' || c == '_' || c == '.' || c.is_whitespace())
        .to_uppercase()
}

fn is_camera_counter(value: &str) -> bool {
    let lower = value.to_lowercase();
    let (prefix, rest) = lower.split_at(
        lower
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(lower.len()),
    );
    let prefix = prefix.trim_end_matches(['_', '-', ' ', '(', '[', '#']);
    // Separators count as part of the counter: a Pixel writes the date and
    // the time as PXL_20260628_132305, and a browser writes download (3) —
    // both are still just counters.
    rest.chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '_' | '-' | ')' | ']' | ' '))
        && CAMERA_COUNTERS.contains(&prefix)
}

/// `MAW_243_20260628_132305`: prefix, index, date, time. The index is the
/// identity and the overlay carries it; the filename is the app's bookkeeping.
fn is_capture_app_name(value: &str) -> bool {
    let parts: Vec<&str> = value.split('_').collect();
    parts.len() == 4
        && parts[0].chars().all(|c| c.is_ascii_alphabetic())
        && parts[1].chars().all(|c| c.is_ascii_digit())
        && parts[2].len() == 8
        && parts[2].chars().all(|c| c.is_ascii_digit())
        && parts[3].len() == 6
        && parts[3].chars().all(|c| c.is_ascii_digit())
}

/// Read every identifier out of a photo's recognized text.
///
/// Takes all of a photo's lines at once because identifiers straddle them:
/// OCR splits "Index number" and "333" apart as often as it keeps them
/// together, and a label on one line naming a number on the next is the normal
/// case, not an edge case.
pub fn identifiers(lines: &[String]) -> Vec<AssetId> {
    let mut found: BTreeSet<AssetId> = BTreeSet::new();
    let normalized: Vec<String> = lines.iter().map(|l| l.trim().to_lowercase()).collect();

    for (i, line) in normalized.iter().enumerate() {
        // A label with its number on the same line: "index number 333",
        // "Index number: 171", "index number197".
        for (phrase, kind) in LABELS {
            let Some(at) = line.find(phrase) else {
                continue;
            };
            let rest = &line[at + phrase.len()..];
            if let Some(value) = leading_value(rest) {
                found.insert(AssetId {
                    kind: (*kind).to_string(),
                    value,
                });
            } else if rest.trim().is_empty() {
                // The label ended the line; the number is on the next one.
                if let Some(value) = normalized.get(i + 1).and_then(|n| leading_value(n)) {
                    found.insert(AssetId {
                        kind: (*kind).to_string(),
                        value,
                    });
                }
            }
        }
    }
    found.into_iter().collect()
}

/// The value at the start of `text`, if it begins with one.
///
/// Alphanumeric values are accepted here — `4471`, `TX-4471`, `4A-77B` —
/// which would be far too loose on its own. It is only safe because a label
/// preceded it: something in the photo said this was a serial, a pole, an
/// index. That word is the whole difference between reading an identifier and
/// inventing one.
fn leading_value(text: &str) -> Option<String> {
    let value: String = text
        .trim_start_matches(|c: char| c == ':' || c == '#' || c == '.' || c.is_whitespace())
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '/')
        .collect();
    let value = value.trim_matches(|c: char| c == '-' || c == '/');
    // "Index number197" matches the short label "index" too, leaving
    // "number197" as the value. The longer phrase already read it correctly;
    // a value that begins with a label word is that same fact, mangled.
    let leading_word: String = value
        .chars()
        .take_while(|c| c.is_alphabetic())
        .collect::<String>()
        .to_lowercase();
    if !leading_word.is_empty()
        && LABELS.iter().any(|(phrase, kind)| {
            phrase.split_whitespace().any(|w| w == leading_word) || *kind == leading_word
        })
    {
        return None;
    }
    let digits = value.chars().filter(char::is_ascii_digit).count();
    // Needs a number in it, and not so long a number that it is a coordinate
    // or a timestamp. A single digit is as likely to be a misread as a name.
    if !(2..=MAX_DIGITS).contains(&digits) || value.chars().count() > 16 {
        return None;
    }
    Some(value.to_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn labels(v: &[&str]) -> Vec<String> {
        identifiers(&lines(v)).iter().map(AssetId::label).collect()
    }

    #[test]
    fn reads_the_index_number_a_crew_stencilled_on() {
        // The three spellings a real field app produced, OCR and all.
        assert_eq!(labels(&["Index number 333"]), vec!["index 333"]);
        assert_eq!(labels(&["Index number: 171"]), vec!["index 171"]);
        assert_eq!(labels(&["Index number197"]), vec!["index 197"]);
    }

    #[test]
    fn a_label_on_one_line_claims_the_number_on_the_next() {
        // OCR splits lines wherever it likes; a label and its number are one
        // fact whether or not they survived as one line.
        assert_eq!(labels(&["MAW", "Index number", "333"]), vec!["index 333"]);
    }

    #[test]
    fn reads_labelled_pole_and_span_numbers() {
        assert_eq!(
            labels(&["POLE 12", "SPAN 220"]),
            vec!["pole 12", "span 220"]
        );
        assert_eq!(labels(&["Serial no. 88421"]), vec!["serial 88421"]);
    }

    #[test]
    fn an_unlabelled_code_is_not_an_identifier() {
        // Measured on a real library: reading bare letters-and-digits tokens
        // invented 238 assets that do not exist. A number is a name only when
        // something says what it names.
        assert!(labels(&["TX-4471"]).is_empty());
        assert!(labels(&["AFIG10850", "ASSEMBLY7", "AAAU4"]).is_empty());
        // Labelled, the same code is read — the word is what makes it safe.
        assert_eq!(labels(&["tag TX-4471"]), vec!["tag TX-4471"]);
        assert_eq!(labels(&["Serial 4A-77B"]), vec!["serial 4A-77B"]);
    }

    #[test]
    fn what_a_field_photo_carries_that_is_not_an_identifier() {
        // Everything else in a real overlay: a timestamp, coordinates, a
        // street address, a county. None of it names an asset.
        let overlay = lines(&[
            "MAW",
            "Jul 1, 2026 12:23:03 PM",
            "38.768438202 -90.324278790",
            "299 Buddie Avenue",
            "St. Louis County, Missouri",
        ]);
        assert!(
            identifiers(&overlay).is_empty(),
            "{:?}",
            identifiers(&overlay)
        );
    }

    #[test]
    fn misread_foliage_does_not_become_an_asset() {
        // Verbatim from what a detector read off trees and sky on a real
        // library. An identifier scheme that accepts this invents hundreds of
        // assets that never existed.
        let junk = lines(&[
            "E0 UoCaBc",
            "OOOOC",
            "3OOOC",
            "ISU19N",
            "WTRT?ECC NTDNKERACCATA CHeddaah",
            "LLAAAN!AALL AHA-HHAF-EFFH-LLE",
        ]);
        assert!(identifiers(&junk).is_empty(), "{:?}", identifiers(&junk));
    }

    #[test]
    fn numbers_that_are_too_long_or_too_short_are_not_names() {
        assert!(labels(&["index number 1"]).is_empty());
        assert!(labels(&["index number 123456789012"]).is_empty());
    }

    #[test]
    fn a_work_order_in_the_file_name_is_read_as_what_the_photo_is_of() {
        // Verbatim from the real library. The crew files a ticket number; the
        // capture app never burns it into the pixels, so the name is the only
        // place it exists.
        let ticket = |n: &str| from_filename(n).map(|a| a.label());
        assert_eq!(
            ticket("NJUNS-7005116_Pre.jpg").as_deref(),
            Some("ticket NJUNS-7005116")
        );
        // …and its other half lands on exactly the same thing, which is the
        // whole point: one job, photographed before and after.
        assert_eq!(
            ticket("NJUNS-7005116_Post.jpg"),
            ticket("NJUNS-7005116_Pre.jpg")
        );
        assert_eq!(
            ticket("A01ZFNR-TW-2020.JPG").as_deref(),
            Some("ticket A01ZFNR-TW-2020")
        );
        // Two photos of one job, numbered.
        assert_eq!(ticket("79604A-1.4.JPG"), ticket("79604A-1.3.JPG"));
        // The same ticket typed with spaces around the dashes is that ticket.
        assert_eq!(
            ticket("A0501PR - TWC - 2025-1.1.JPG"),
            ticket("A0501PR-TWC-2025-1.2.JPG")
        );
    }

    #[test]
    fn a_camera_counter_is_not_a_work_order() {
        // 940 photos of the real library are named like this. Reading them
        // would give every photo a private asset that names nothing.
        assert_eq!(from_filename("TC_01412.JPG"), None);
        assert_eq!(from_filename("IMG_9107.HEIC"), None);
        assert_eq!(from_filename("DSC_0042.jpg"), None);
        assert_eq!(from_filename("PXL_20260628_132305.jpg"), None);
        // The capture app's own name: the index is in the overlay, read from
        // the pixels, and the rest of this is a timestamp.
        assert_eq!(from_filename("MAW_243_20260628_132305.jpg"), None);
        // Nor is Tessera's own copy of one — and a copy of a ticket's photo
        // is a photo of the same ticket.
        assert_eq!(from_filename("MAW_243_20260628_132305 (edited).jpg"), None);
        assert_eq!(
            from_filename("MAW_243_20260628_132305 (edited 2).jpg"),
            None
        );
        assert_eq!(
            from_filename("NJUNS-4471_Pre (edited 3).jpg"),
            from_filename("NJUNS-4471_Pre.jpg")
        );
        assert!(from_filename("NJUNS-4471_Pre.jpg").is_some());
        // A name with no number in it names nothing.
        assert_eq!(from_filename("front.jpg"), None);
        assert_eq!(from_filename("scan.jpeg"), None);
        // An export is a counter with a noun in front of it. A library full
        // of these would otherwise get one asset per photo.
        assert_eq!(from_filename("image_00123.jpg"), None);
        assert_eq!(from_filename("screenshot-4.png"), None);
        assert_eq!(from_filename("download (3).jpg"), None);
    }

    #[test]
    fn a_label_reads_back_into_the_identifier_it_came_from() {
        // The owner's correction arrives as the label the interface showed
        // them, and has to become the same fact it displaced.
        let id = &identifiers(&lines(&["Index number 333"]))[0];
        assert_eq!(AssetId::parse(&id.label()).as_ref(), Some(id));
        assert_eq!(
            AssetId::parse("pole 4471"),
            Some(AssetId {
                kind: "pole".into(),
                value: "4471".into()
            })
        );
        // Typed by hand, without a kind: they mean the thing called 4471.
        assert_eq!(
            AssetId::parse("  4471 "),
            Some(AssetId {
                kind: "asset".into(),
                value: "4471".into()
            })
        );
        assert_eq!(AssetId::parse("   "), None);
    }

    #[test]
    fn the_same_asset_is_only_named_once_per_photo() {
        // A stencil photographed twice in one frame, or OCR reading it twice.
        assert_eq!(
            labels(&["Index number 333", "index 333", "INDEX NUMBER 333"]),
            vec!["index 333"]
        );
    }
}
