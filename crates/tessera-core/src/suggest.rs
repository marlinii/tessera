//! Surfacing (spec §10.4, proposal discipline §6): the library noticing a
//! set of photos worth gathering — "9 photos of Mom and Grandpa you have
//! never opened, 2014–2019: an album?" — and saying so, to the owner on
//! their screen and to an agent that may bring it up unasked.
//!
//! Precision over delight: a suggestion is made only of what the library
//! is sure of — people the owner named, occasions it found — and only when
//! the photos have gone unopened. Each is one tap to take (an album is
//! made) or to turn down (it is not made again), and either answer is a
//! correction, undone from the Corrections screen.

//!
//! What is offered:
//!
//! - **faded** — someone the owner named, not photographed for two years,
//!   with at least eight photos none opened here: the grandparent whose
//!   pictures stopped;
//! - **together** — two people the owner *named*, not photographed
//!   together for two years, in at least six photos together none opened
//!   here: a tie that has faded, not the couple photographed every week;
//! - **an occasion** — a trip, a gathering, a milestone the brain found
//!   (never work), at least eight photos and nine in ten of them never
//!   opened.
//!
//! Only photos taken more than a year ago, active, outside every vault, not
//! sensitive. A set already half in albums the owner made is gathered, and
//! not offered. What is read from the face layer is marked `from_faces`,
//! and offered to an agent only when the owner let it see people (Design
//! Law 7).

use std::collections::HashSet;

use serde::Serialize;
use serde_json::json;

use crate::brain::{BrainStore, EventKind};
use crate::error::Result;
use crate::face::{FaceStore, NamedPerson};
use crate::model::{AlbumId, NewAlbum, PhotoId, Timestamp};
use crate::store::{AlbumStore, PhotoStore};

/// What a suggestion gathers.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionKind {
    /// Two people the owner named, in photos together.
    Together,
    /// Someone the owner named who has not been photographed for years.
    Faded,
    /// A trip, a gathering, a milestone the library found.
    Occasion,
}

/// A set of photos worth gathering, and the words to offer it in.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Suggestion {
    /// Stable while the set is what it is: what an answer is recorded
    /// against, so a suggestion turned down is not made again.
    pub key: String,
    /// What it gathers.
    pub kind: SuggestionKind,
    /// The album it would make.
    pub title: String,
    /// The offer, in a sentence.
    pub sentence: String,
    /// The photos, oldest first.
    pub photos: Vec<PhotoId>,
    /// The first and last of them.
    pub from: Timestamp,
    /// See `from`.
    pub to: Timestamp,
    /// Read from the face layer: offered to an agent only when the owner
    /// let it see people (Design Law 7).
    pub from_faces: bool,
}

/// What the library knows that suggestions are made of, beyond the face
/// layer and the brain.
pub trait SuggestStore {
    /// Of `photos`, those a suggestion may offer, with when each was taken,
    /// oldest first: active, outside every vault, not sensitive, taken
    /// before `before`, never opened here.
    fn unopened_before(
        &self,
        photos: &[PhotoId],
        before: Timestamp,
    ) -> Result<Vec<(PhotoId, Timestamp)>>;

    /// Active photos outside every vault taken in `[from, to]`.
    fn taken_between(&self, from: Timestamp, to: Timestamp) -> Result<Vec<PhotoId>>;

    /// Which of `photos` are already in an album the owner made.
    fn in_albums(&self, photos: &[PhotoId]) -> Result<HashSet<PhotoId>>;

    /// Delete an album when nothing is left in it and no space is made of
    /// it — undoing an album a suggestion made. `false` if it was kept.
    fn delete_album_if_empty(&self, album: AlbumId) -> Result<bool>;
}

const DAY_MS: i64 = 86_400_000;
const YEAR_MS: i64 = 365 * DAY_MS;

/// Photos old enough to have been forgotten: taken more than a year ago.
const FORGOTTEN_AFTER: i64 = YEAR_MS;

/// Someone not photographed for this long has faded from the library.
const FADED_AFTER: i64 = 2 * YEAR_MS;

/// The fewest unopened photos each kind is offered for.
const MIN_TOGETHER: usize = 6;
const MIN_FADED: usize = 8;
const MIN_OCCASION: usize = 8;

/// Of an occasion's photos, at least this share never opened: one looked
/// at last month is not forgotten.
const OCCASION_UNOPENED: f32 = 0.9;

/// A set this much in albums already is already gathered.
const GATHERED: f32 = 0.5;

/// The most-photographed named people paired: twelve make sixty-six pairs.
const PAIRED: usize = 12;

/// The prefix of an answer's correction target.
pub const ANSWER: &str = "suggestion:";

/// Whether `album` was made by saying yes to a suggestion about people —
/// so its name is theirs, and its photos are the ones the face layer picked
/// as theirs. While that answer stands (it goes when faces are turned off)
/// the album is face-layer knowledge, and only those let see people see it.
pub fn gathered_by_faces<S: BrainStore + ?Sized>(store: &S, album: AlbumId) -> Result<bool> {
    for prefix in ["suggestion:faded:", "suggestion:together:"] {
        for c in store.corrections_for(prefix)? {
            let after: serde_json::Value = c
                .after_json
                .as_deref()
                .and_then(|j| serde_json::from_str(j).ok())
                .unwrap_or_default();
            if after["album"].as_i64() == Some(album.0) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn year(ms: i64) -> i64 {
    Timestamp(ms).civil().0
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn month_year(ms: i64) -> String {
    let (y, m, _) = Timestamp(ms).civil();
    format!("{} {y}", MONTHS[(m as usize).saturating_sub(1).min(11)])
}

fn years(from: i64, to: i64) -> String {
    let (a, b) = (year(from), year(to));
    if a == b {
        format!("{a}")
    } else {
        format!("{a}–{b}")
    }
}

fn photos(n: usize) -> String {
    if n == 1 {
        "1 photo".into()
    } else {
        format!("{n} photos")
    }
}

/// Keys answered already — yes or no.
fn answered<S: BrainStore>(store: &S) -> Result<HashSet<String>> {
    Ok(store
        .corrections_for(ANSWER)?
        .into_iter()
        .filter_map(|c| c.target.strip_prefix(ANSWER).map(str::to_string))
        .collect())
}

/// Whether the newest of `ids` (newest first, as the face layer lists
/// them) was taken long enough ago to have faded — opened or not.
fn faded<S: PhotoStore>(store: &S, ids: &[PhotoId], now: Timestamp) -> Result<bool> {
    let last = match ids.first() {
        Some(id) => store.get_photo(*id)?.and_then(|p| p.taken_at),
        None => None,
    };
    Ok(last.is_some_and(|t| now.0 - t.0 >= FADED_AFTER))
}

/// The unopened, old-enough photos of a set, unless too few or gathered.
fn worth<S: SuggestStore>(
    store: &S,
    ids: &[PhotoId],
    before: Timestamp,
    min: usize,
) -> Result<Option<Vec<(PhotoId, Timestamp)>>> {
    if ids.len() < min {
        return Ok(None);
    }
    let unopened = store.unopened_before(ids, before)?;
    if unopened.len() < min {
        return Ok(None);
    }
    let only: Vec<PhotoId> = unopened.iter().map(|(p, _)| *p).collect();
    let gathered = store.in_albums(&only)?.len();
    if gathered as f32 >= GATHERED * only.len() as f32 {
        return Ok(None);
    }
    Ok(Some(unopened))
}

fn suggestion(
    key: String,
    kind: SuggestionKind,
    title: String,
    sentence: impl FnOnce(usize, i64, i64) -> String,
    set: Vec<(PhotoId, Timestamp)>,
) -> Suggestion {
    let (from, to) = (set[0].1, set[set.len() - 1].1);
    Suggestion {
        sentence: sentence(set.len(), from.0, to.0),
        key,
        from_faces: kind != SuggestionKind::Occasion,
        kind,
        title,
        photos: set.into_iter().map(|(p, _)| p).collect(),
        from,
        to,
    }
}

/// What is worth gathering now, best first: someone who faded, then a tie
/// that faded, then an occasion; within each, the longest forgotten first. `people` says whether the face layer may be read —
/// the owner's screen yes; an agent only when granted people.
pub fn suggestions<S>(
    store: &S,
    now: Timestamp,
    people: bool,
    limit: usize,
) -> Result<Vec<Suggestion>>
where
    S: FaceStore + BrainStore + PhotoStore + SuggestStore,
{
    let before = Timestamp(now.0 - FORGOTTEN_AFTER);
    let done = answered(store)?;
    let mut out = Vec::new();

    if people {
        let mut named: Vec<NamedPerson> = store.named_people()?;
        named.truncate(PAIRED);
        for (i, a) in named.iter().enumerate() {
            for b in &named[i + 1..] {
                let (ka, kb) = if a.key < b.key { (a, b) } else { (b, a) };
                let key = format!("together:{}+{}", ka.key, kb.key);
                if done.contains(&key) {
                    continue;
                }
                // Newest first: a pair photographed together lately is a
                // life going on, not a memory to bring back.
                let ids = store.photos_together(a.cluster_id, b.cluster_id)?;
                if !faded(store, &ids, now)? {
                    continue;
                }
                if let Some(set) = worth(store, &ids, before, MIN_TOGETHER)? {
                    let (an, bn) = (a.name.clone(), b.name.clone());
                    out.push(suggestion(
                        key,
                        SuggestionKind::Together,
                        format!("{an} & {bn}"),
                        |n, f, t| {
                            format!(
                                "{} of {an} and {bn}, {} — you have not opened any of them here. Gather them in an album?",
                                photos(n),
                                years(f, t)
                            )
                        },
                        set,
                    ));
                }
            }
        }
        for p in store.named_people()? {
            let key = format!("faded:{}", p.key);
            if done.contains(&key) {
                continue;
            }
            let ids = store.person_photos(p.cluster_id)?;
            if !faded(store, &ids, now)? {
                continue;
            }
            if let Some(set) = worth(store, &ids, before, MIN_FADED)? {
                let name = p.name.clone();
                out.push(suggestion(
                    key,
                    SuggestionKind::Faded,
                    name.clone(),
                    |n, f, t| {
                        format!(
                            "{} of {name}, {} — the last from {}, and none opened here. An album of them?",
                            photos(n),
                            years(f, t),
                            year(t)
                        )
                    },
                    set,
                ));
            }
        }
    }

    for e in store.list_events()? {
        if e.kind == EventKind::Job || e.time_end.0 >= before.0 {
            continue;
        }
        let key = format!("occasion:{}", e.time_start.0);
        if done.contains(&key) {
            continue;
        }
        let ids = store.taken_between(e.time_start, e.time_end)?;
        let Some(set) = worth(store, &ids, before, MIN_OCCASION)? else {
            continue;
        };
        if (set.len() as f32) < OCCASION_UNOPENED * ids.len() as f32 {
            continue;
        }
        // A trip's title has no date in it; a gathering's has.
        let title = if e.kind == EventKind::Trip {
            format!("{}, {}", e.title, month_year(e.time_start.0))
        } else {
            e.title.clone()
        };
        let named = title.clone();
        out.push(suggestion(
            key,
            SuggestionKind::Occasion,
            title,
            |n, _, _| {
                format!(
                    "{} from {named} — never opened here. Make it an album?",
                    photos(n)
                )
            },
            set,
        ));
    }

    let rank = |s: &Suggestion| match s.kind {
        SuggestionKind::Faded => 0,
        SuggestionKind::Together => 1,
        SuggestionKind::Occasion => 2,
    };
    out.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then(a.to.0.cmp(&b.to.0))
            .then(a.key.cmp(&b.key))
    });
    out.truncate(limit);
    Ok(out)
}

/// What answering a suggestion did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answered {
    /// Yes: this album was made of its photos.
    Album(AlbumId),
    /// No: it is not offered again.
    Declined,
}

/// Answer the suggestion `key` as it stands now — yes makes an album of its
/// photos, named for it; no puts it away — on the record as `by`'s
/// correction. `None` when nothing by that key is offered (any more).
pub fn answer<S>(
    store: &S,
    key: &str,
    yes: bool,
    now: Timestamp,
    people: bool,
    by: &str,
) -> Result<Option<Answered>>
where
    S: FaceStore + BrainStore + PhotoStore + AlbumStore + SuggestStore,
{
    let Some(s) = suggestions(store, now, people, usize::MAX)?
        .into_iter()
        .find(|s| s.key == key)
    else {
        return Ok(None);
    };
    let target = format!("{ANSWER}{key}");
    if !yes {
        store.record_correction(
            &target,
            None,
            Some(&json!({ "dismissed": true, "title": s.title }).to_string()),
            Some(by),
        )?;
        return Ok(Some(Answered::Declined));
    }
    let album = store.create_album(&NewAlbum::manual(s.title.clone()))?;
    for p in &s.photos {
        store.add_photo_to_album(album, *p, Some("suggestion"))?;
    }
    let ids: Vec<i64> = s.photos.iter().map(|p| p.0).collect();
    store.record_correction(
        &target,
        None,
        Some(&json!({ "album": album.0, "photos": ids, "title": s.title }).to_string()),
        Some(by),
    )?;
    Ok(Some(Answered::Album(album)))
}

/// Undo an answer: a "no" needs nothing — the correction gone, it is
/// offered again — and a "yes" takes back out of its album the photos it put
/// there, and the album itself once nothing else is in it or holds it.
pub fn undo<S: AlbumStore + SuggestStore>(store: &S, after: Option<&str>) -> Result<()> {
    let after: serde_json::Value = after
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or(serde_json::Value::Null);
    let Some(album) = after["album"].as_i64().map(AlbumId) else {
        return Ok(());
    };
    for p in after["photos"].as_array().into_iter().flatten() {
        if let Some(id) = p.as_i64() {
            store.remove_photo_from_album(album, PhotoId(id))?;
        }
    }
    store.delete_album_if_empty(album)?;
    Ok(())
}
