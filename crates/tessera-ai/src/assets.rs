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
