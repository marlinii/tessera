//! Reading the address a capture app burnt into the frame.
//!
//! Field capture apps stamp every photo with an index number, a timestamp, a
//! coordinate and a postal address. That address is better evidence than the
//! bundled reverse geocoder for the places this library is actually used: the
//! dataset knows cities of 15,000 and up, and
//! [`crate::geocode::ReverseGeocoder::enrich`] rightly refuses to name a place
//! more than 50 km away — so on rural work the library has no name for a photo
//! at all, while the photo itself is carrying "Shawneetown, Gallatin County,
//! Illinois" in the corner.
//!
//! # Finding the address among everything else on the frame
//!
//! The recogniser returns every scrap of text it can see, and these photos are
//! busy: street signs, a map inset with business names on it, equipment
//! labels. Picking the address out by reading order does not work — measured
//! on real frames, the line directly above "Gallatin County" was "M", and the
//! next one up was a bar on the map inset.
//!
//! What does work is geometry. The stamp is a panel of lines sharing an edge,
//! and nothing else on the frame shares it: on the field library every overlay
//! line ends within 1% of the frame's width of every other, while the map
//! labels sit hundreds of pixels away. So the address is read as a *column* —
//! anchor on the one line whose shape is unmistakable (the coordinate pair),
//! then take the lines below it that line up with it.
//!
//! # What the recogniser gets wrong, and what is done about it
//!
//! Consistently, and in ways worth naming:
//!
//! * `Illinois` comes back as `lllinois` — a capital I read as a lower-case L.
//!   States are matched by folding the characters that look alike (`l`/`1`→`i`,
//!   `0`→`o`, `5`→`s`, `v`→`y`) before comparing, and the canonical spelling
//!   from the table is what gets stored, so a misread state is corrected
//!   rather than recorded.
//! * `County` comes back as `Countv`, and the line picks up a leading quote or
//!   a stray letter (`"St Clair County`, `wSt Clair Countv`).
//! * Digits in the coordinate are unreliable — `37.73` read as `87.73`, a
//!   decimal point dropped entirely. The coordinate is therefore used only as
//!   an anchor, never as a fact: its *shape* says "this is the stamp", and the
//!   GPS in the EXIF remains the source of where the photo was taken.

/// One recognised line, and where it sat on the upright frame.
#[derive(Clone, Copy, Debug)]
pub struct Line<'a> {
    /// The recognised text.
    pub text: &'a str,
    /// `(x, y, width, height)` in pixels.
    pub bbox: (i64, i64, i64, i64),
}

impl<'a> Line<'a> {
    /// A line from a stored OCR region, whose bounds are JSON `[x, y, w, h]`.
    ///
    /// A region without bounds cannot be placed in the column, so it cannot
    /// take part: the geometry is the whole method.
    pub fn from_region(text: &'a str, bbox: Option<&str>) -> Option<Self> {
        let v: Vec<i64> = serde_json::from_str(bbox?).ok()?;
        let [x, y, w, h] = v[..] else { return None };
        Some(Line {
            text,
            bbox: (x, y, w, h),
        })
    }
}

/// A postal address read off the face of a photo.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OverlayPlace {
    /// The town or village — the name the geocoder could not supply.
    pub town: String,
    /// The county, when the stamp carries one.
    pub county: Option<String>,
    /// The state, canonically spelled.
    pub state: &'static str,
}

/// The fifty states, plus the district, as a capture app spells them.
const STATES: &[&str] = &[
    "Alabama", "Alaska", "Arizona", "Arkansas", "California", "Colorado", "Connecticut",
    "Delaware", "District of Columbia", "Florida", "Georgia", "Hawaii", "Idaho", "Illinois",
    "Indiana", "Iowa", "Kansas", "Kentucky", "Louisiana", "Maine", "Maryland", "Massachusetts",
    "Michigan", "Minnesota", "Mississippi", "Missouri", "Montana", "Nebraska", "Nevada",
    "New Hampshire", "New Jersey", "New Mexico", "New York", "North Carolina", "North Dakota",
    "Ohio", "Oklahoma", "Oregon", "Pennsylvania", "Rhode Island", "South Carolina",
    "South Dakota", "Tennessee", "Texas", "Utah", "Vermont", "Virginia", "Washington",
    "West Virginia", "Wisconsin", "Wyoming",
];

/// Words that make a line a street rather than a place.
const STREET_WORDS: &[&str] = &[
    "street", "st", "avenue", "ave", "road", "rd", "drive", "dr", "lane", "ln", "boulevard",
    "blvd", "highway", "hwy", "court", "ct", "circle", "cir", "way", "place", "pl", "route",
    "terrace", "parkway", "pkwy", "trail",
];

/// Fold the characters a recogniser confuses, so `lllinois` meets `Illinois`.
///
/// Digits are mapped before anything is discarded: `Illinois` comes back as
/// `1 linois` often enough that dropping the `1` as punctuation loses the
/// letter it was standing in for.
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c.to_ascii_lowercase() {
            'l' | '1' => 'i',
            '0' => 'o',
            '5' => 's',
            'v' => 'y',
            other => other,
        })
        .filter(char::is_ascii_alphabetic)
        .collect()
}

/// Levenshtein distance, capped: anything past `max` is just "too far".
fn distance(a: &str, b: &str, max: usize) -> usize {
    if a.len().abs_diff(b.len()) > max {
        return max + 1;
    }
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut row = vec![0usize; b.len() + 1];
    for (i, ca) in a.chars().enumerate() {
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != *cb);
            row[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(row[j] + 1);
        }
        std::mem::swap(&mut prev, &mut row);
    }
    prev[b.len()]
}

/// The canonical state this line names, if it names one.
///
/// Folding alone is not enough. Measured on real frames, `Illinois` comes
/// back as `lllinois`, as `1 linois` and as `Mlinois` — the last two are
/// missing a letter outright, so no amount of character-mapping will make
/// them equal. What does work is nearness, with one guard: the best match has
/// to be *clearly* the best. A line that is equally near two states names
/// neither.
///
/// The guard is not a guarantee. `Arkansas` is two edits from `Kansas`, so a
/// badly enough mangled one can read as the other — the states are simply
/// that close, and no amount of care here separates them. Anything relying on
/// this should treat the state as the weakest part of the address; the town
/// and the county are what the geocoder could not supply anyway.
fn state_of(text: &str) -> Option<&'static str> {
    let folded = fold(text);
    if folded.len() < 4 {
        return None;
    }
    // One edit in a short name, two in a long one — measured against the
    // *state's* length, not the misreading's, because a dropped letter makes
    // the misreading shorter than the thing it is a misreading of.
    let mut best: Option<(usize, &'static str)> = None;
    let mut runner_up = usize::MAX;
    for state in STATES.iter().copied() {
        let target = fold(state);
        let budget = if target.len() >= 8 { 2 } else { 1 };
        let d = distance(&folded, &target, budget);
        if d > budget {
            continue;
        }
        match best {
            Some((bd, _)) if d >= bd => runner_up = runner_up.min(d),
            _ => {
                if let Some((bd, _)) = best {
                    runner_up = runner_up.min(bd);
                }
                best = Some((d, state));
            }
        }
    }
    // A line that is equally near two states names neither.
    match best {
        Some((d, state)) if d < runner_up => Some(state),
        _ => None,
    }
}

/// The county this line names, if it names one.
fn county_of(text: &str) -> Option<String> {
    let cleaned = text.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    let (name, last) = cleaned.rsplit_once(char::is_whitespace)?;
    if fold(last) != "county" {
        return None;
    }
    let name = name.trim();
    // A stray lower-case letter glued to the front of the name — `wSt Clair`.
    let name = match name.chars().next() {
        Some(first)
            if first.is_ascii_lowercase()
                && name.chars().nth(1).is_some_and(|c| c.is_ascii_uppercase()) =>
        {
            &name[first.len_utf8()..]
        }
        _ => name,
    };
    (!name.is_empty()).then(|| name.to_string())
}

/// Whether a line reads like the name of a town.
fn plausible_town(text: &str) -> bool {
    let t = text.trim();
    if t.len() < 3 || t.chars().any(|c| c.is_ascii_digit()) {
        return false;
    }
    if !t.starts_with(|c: char| c.is_ascii_uppercase()) {
        return false;
    }
    if !t
        .chars()
        .all(|c| c.is_ascii_alphabetic() || " .'-".contains(c))
    {
        return false;
    }
    // A street is an address line, not a place; so is a county or a state,
    // which are picked out on their own.
    let last = t.rsplit(char::is_whitespace).next().unwrap_or(t);
    !STREET_WORDS.contains(&fold(last).as_str()) && county_of(t).is_none() && state_of(t).is_none()
}

/// Whether a line looks like the stamp's coordinate pair.
///
/// Deliberately loose about the digits, which the recogniser gets wrong, and
/// strict about the shape, which it does not: a long run of digits with a
/// decimal point in it, twice.
fn looks_like_coordinates(text: &str) -> bool {
    let parts: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|p| !p.is_empty())
        .collect();
    let numeric = parts
        .iter()
        .filter(|p| {
            let digits = p.chars().filter(char::is_ascii_digit).count();
            digits >= 6 && p.chars().all(|c| c.is_ascii_digit() || c == '.')
        })
        .count();
    numeric >= 2
}

/// The address a capture app stamped on this frame, if it stamped one.
///
/// `lines` are the recognised regions of the **upright** frame — the decode
/// seam applies EXIF orientation, so a photo from a phone held upright is
/// already the right way up by the time it reaches here.
pub fn read_place(lines: &[Line<'_>]) -> Option<OverlayPlace> {
    let anchor = lines.iter().find(|l| looks_like_coordinates(l.text))?;
    let (ax, ay, aw, ah) = anchor.bbox;
    let anchor_right = ax + aw;
    // A line-height of slack: the stamp's lines share an edge to within a few
    // pixels, and nothing else on the frame comes close.
    let slack = (ah * 3 / 2).max(24);

    let mut column: Vec<&Line<'_>> = lines
        .iter()
        .filter(|l| {
            let (x, y, w, _) = l.bbox;
            y > ay && ((x + w) - anchor_right).abs() <= slack
        })
        .collect();
    column.sort_by_key(|l| l.bbox.1);

    let state = column.iter().find_map(|l| state_of(l.text))?;
    // The town sits directly above the county, or above the state when the
    // stamp carries no county — with whatever the recogniser hallucinated in
    // between skipped over.
    let below = column
        .iter()
        .position(|l| county_of(l.text).is_some())
        .or_else(|| column.iter().position(|l| state_of(l.text).is_some()))?;
    let county = column.get(below).and_then(|l| county_of(l.text));
    let town = column[..below]
        .iter()
        .rev()
        .find(|l| plausible_town(l.text))?
        .text
        .trim()
        .to_string();

    Some(OverlayPlace {
        town,
        county,
        state,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One recognised line as the tests write it: text, then `(x, y, w, h)`.
    type Row<'a> = (&'a str, (i64, i64, i64, i64));

    /// Build lines from `(text, (x, y, w, h))` pairs.
    fn lines<'a>(rows: &'a [Row<'a>]) -> Vec<Line<'a>> {
        rows.iter()
            .map(|(text, bbox)| Line {
                text,
                bbox: *bbox,
            })
            .collect()
    }

    /// Recognised output from a real frame, verbatim — including the stray
    /// "M" the recogniser put between the town and the county, and the bar on
    /// the map inset that reading order would have picked instead.
    const SHAWNEETOWN: &[Row<'static>] = &[
        ("MAW", (2684, 2932, 313, 91)),
        ("J mco", (742, 2963, 94, 35)),
        ("Index number 147", (1962, 3048, 1037, 104)),
        ("ckin", (6, 3144, 470, 115)),
        ("JJun 25, 2026 7:31:07 PM", (1571, 3197, 1402, 103)),
        ("37.71775506 88.18127449", (1452, 3319, 1512, 101)),
        ("? East Logan Avenue", (1642, 3473, 1327, 110)),
        ("257", (1691, 3480, 214, 85)),
        ("E'Logan Ave", (106, 3494, 203, 75)),
        ("Shawneetown", (2209, 3601, 786, 112)),
        ("M", (2984, 3664, 11, 11)),
        ("Belle Beauty Bar", (2, 3745, 334, 41)),
        ("Gallatin County", (2146, 3752, 849, 99)),
        ("Lnco n Street", (62, 3864, 310, 39)),
        ("lllinois", (2635, 3876, 352, 92)),
        ("GooolePub", (27, 3916, 295, 52)),
    ];

    #[test]
    fn the_address_is_read_out_of_the_stamp_not_the_reading_order() {
        let rows = lines(SHAWNEETOWN);
        let place = read_place(&rows).expect("the stamp carries an address");
        assert_eq!(place.town, "Shawneetown");
        assert_eq!(place.county.as_deref(), Some("Gallatin"));
        // Read as `lllinois`; stored as the state it is.
        assert_eq!(place.state, "Illinois");
    }

    #[test]
    fn a_business_on_the_map_inset_is_not_the_town() {
        // The same frame's neighbour. Reading order puts "Belle Beauty Ban"
        // closer to the county line than the town is; the column does not.
        let rows = lines(&[
            ("ndex n?mber: 148", (2002, 3043, 979, 117)),
            ("Galt AVe WestwoodRd", (270, 3110, 624, 27)),
            ("37.71766282 88.18146254", (1452, 3318, 1522, 98)),
            (r#"" 251 East Logan Avenue"#, (1594, 3474, 1375, 110)),
            ("E Logan AV", (121, 3486, 194, 73)),
            ("Shawneetown", (2207, 3601, 765, 87)),
            ("Belle Beauty Ban", (3, 3728, 346, 44)),
            ("Gallatin County", (2146, 3754, 847, 105)),
            ("w Lincoln Street", (8, 3847, 377, 58)),
            ("lllinois", (2637, 3874, 342, 95)),
            ("Goodle& Pub", (28, 3912, 308, 47)),
        ]);
        let place = read_place(&rows).expect("the stamp carries an address");
        assert_eq!(place.town, "Shawneetown");
    }

    #[test]
    fn a_coordinate_the_recogniser_mangled_is_still_an_anchor() {
        // `37.79925491` came back without its leading 3 and without the space
        // before the longitude. It is never used as a number — only its shape
        // says "the stamp starts here".
        let rows = lines(&[
            ("Index number: 156", (1960, 3053, 1018, 97)),
            ("Jun 25, 2026 9:19:24 PM", (1609, 3198, 1363, 100)),
            ("7.79925491-88.25066815", (1532, 3322, 1441, 97)),
            ("915 East Main Street", (1836, 3442, 1163, 106)),
            ("E Main St", (243, 3535, 195, 42)),
            ("Ridgway", (2521, 3591, 476, 127)),
            ("thS", (3, 3649, 375, 113)),
            ("Gallatin County", (2146, 3749, 844, 110)),
            ("E Mary St", (119, 3825, 160, 32)),
            ("lllinois", (2635, 3878, 345, 91)),
        ]);
        let place = read_place(&rows).expect("the stamp carries an address");
        assert_eq!(place.town, "Ridgway");
        assert_eq!(place.county.as_deref(), Some("Gallatin"));
    }

    #[test]
    fn a_frame_with_no_stamp_yields_nothing() {
        let rows = lines(&[
            ("STOP", (100, 100, 200, 80)),
            ("Belle Beauty Bar", (2, 3745, 334, 41)),
            ("Lincoln Street", (62, 3864, 310, 39)),
        ]);
        assert_eq!(read_place(&rows), None);
        // A stamp with a coordinate but no address — measured on real frames,
        // about one in four — is not half an answer.
        let rows = lines(&[
            ("Index number: 152", (1963, 3023, 1019, 104)),
            ("37.73547143 88.26560335", (1455, 3325, 1519, 101)),
            ("Google", (27, 3916, 295, 52)),
        ]);
        assert_eq!(read_place(&rows), None);
    }

    #[test]
    fn states_survive_the_letters_a_recogniser_confuses() {
        assert_eq!(state_of("lllinois"), Some("Illinois"));
        assert_eq!(state_of(r#""lllinois"#), Some("Illinois"));
        assert_eq!(state_of("lowa"), Some("Iowa"));
        assert_eq!(state_of("Mlssouri"), Some("Missouri"));
        assert_eq!(state_of("Kentuckv"), Some("Kentucky"));
        assert_eq!(state_of("Shawneetown"), None);
        // Read badly enough to be missing a letter — both measured.
        assert_eq!(state_of("1 linois"), Some("Illinois"));
        assert_eq!(state_of("Mlinois"), Some("Illinois"));

        // No two states may fold to the same word — that would make them
        // indistinguishable however carefully they were read.
        for (i, a) in STATES.iter().enumerate() {
            for b in &STATES[i + 1..] {
                assert!(fold(a) != fold(b), "{a} and {b} fold together");
            }
        }

        // Some states are genuinely near neighbours: `Arkansas` is two edits
        // from `Kansas`. Nearness cannot tell those apart, so the guarantee
        // is narrower and is what is asserted here — each still reads as
        // itself, and a word that sits equally near two states names neither.
        assert_eq!(state_of("Arkansas"), Some("Arkansas"));
        assert_eq!(state_of("Kansas"), Some("Kansas"));
        assert_eq!(state_of("Virginia"), Some("Virginia"));
        assert_eq!(state_of("West Virginia"), Some("West Virginia"));
    }

    #[test]
    fn counties_survive_their_own_misreadings() {
        assert_eq!(county_of("Gallatin County"), Some("Gallatin".into()));
        assert_eq!(county_of(r#""St Clair County"#), Some("St Clair".into()));
        assert_eq!(county_of("wSt Clair Countv"), Some("St Clair".into()));
        assert_eq!(county_of("Shawneetown"), None);
        assert_eq!(county_of("County"), None);
    }
}
