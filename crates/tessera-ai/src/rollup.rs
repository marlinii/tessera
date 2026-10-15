//! Pass 4 — cross-photo inference (spec §6): events from temporal + spatial
//! clustering, place entities from recurring locations, and Tier-1 rollups.
//!
//! Everything here is derived deterministically from facts earlier passes
//! wrote (time, geocoded places, captions), biased to **precision over
//! delight** (spec `[answer #7]`): an event is only asserted when the signal
//! is strong. The pass is a wipe-and-rebuild over the BRAIN layer, so it is
//! idempotent and cheap to re-run after every scan.

use std::collections::{BTreeMap, HashMap, HashSet};

use tessera_core::{
    BrainStore, CaptionStore, EntityId, EntityKind, EventKind, OcrStore, PhotoId, PhotoStore,
    Result, RollupScope, TagStore, Timestamp,
};
use time::OffsetDateTime;

/// A new photo session starts after this much silence.
const SESSION_GAP_MS: i64 = 6 * 60 * 60 * 1000;
/// Same-place sessions this close merge into one multi-day cluster (trips).
const TRIP_MERGE_GAP_MS: i64 = 48 * 60 * 60 * 1000;
/// A multi-day away cluster needs at least this many photos to be a trip.
const MIN_TRIP_PHOTOS: usize = 3;
/// A single-day cluster needs at least this many photos to be a gathering.
const MIN_GATHERING_PHOTOS: usize = 8;

/// Share of a cluster's photos that must show field work before the cluster is
/// called a job rather than a gathering.
///
/// Measured against a real job log of 831 utility-pole photos: every one of
/// its 25 clusters ran between 75% and 100%, most at 96% or above. Sixty
/// percent sits clear of that and nowhere near a birthday party.
const JOB_FIELDWORK_SHARE: f64 = 0.6;
/// A place becomes an entity at this many photos…
const MIN_PLACE_PHOTOS: usize = 5;
/// …spread over at least this many distinct days.
const MIN_PLACE_DAYS: usize = 2;
/// How many caption terms a rollup quotes.
const TOP_TERMS: usize = 4;

/// Caption words too generic to say anything about a photo's subject.
const STOPWORDS: &[&str] = &[
    "the",
    "and",
    "with",
    "this",
    "that",
    "there",
    "are",
    "was",
    "were",
    "has",
    "have",
    "its",
    "for",
    "from",
    "into",
    "over",
    "under",
    "near",
    "next",
    "beside",
    "against",
    "image",
    "photo",
    "photograph",
    "picture",
    "shot",
    "view",
    "scene",
    "background",
    "foreground",
    "close",
    "closeup",
    "style",
    "features",
    "featuring",
    "depicts",
    "depicting",
    "shows",
    "showing",
    "visible",
    "appears",
    "set",
    "large",
    "small",
    "several",
    "some",
    "very",
];

/// What [`RollupEngine::run`] built.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct BrainReport {
    /// Entities resolved.
    pub entities: u64,
    /// Events detected.
    pub events: u64,
    /// Rollups written.
    pub rollups: u64,
}

/// Per-photo facts the pass works from.
struct Facts {
    id: PhotoId,
    taken: Option<i64>,
    place: Option<String>,
    words: Vec<String>,
    /// Whether anything in this frame says "someone was working here".
    fieldwork: bool,
    /// Identifiers read off the photo: the pole tag, the stencilled index
    /// number, the serial plate (spec §6).
    assets: Vec<crate::assets::AssetId>,
}

/// A cluster of photos contiguous in time (and, for trips, place).
struct Cluster<'a> {
    photos: Vec<&'a Facts>,
    place: Option<String>,
}

impl Cluster<'_> {
    fn start(&self) -> i64 {
        self.photos.first().and_then(|f| f.taken).unwrap_or(0)
    }
    fn end(&self) -> i64 {
        self.photos.last().and_then(|f| f.taken).unwrap_or(0)
    }
    fn distinct_days(&self) -> usize {
        self.photos
            .iter()
            .filter_map(|f| f.taken.map(day_key))
            .collect::<HashSet<_>>()
            .len()
    }
}

/// Runs Pass 4 over a store that holds photos, captions, and the BRAIN layer.
pub struct RollupEngine<'a, S> {
    store: &'a S,
}

impl<'a, S> RollupEngine<'a, S>
where
    S: PhotoStore + CaptionStore + TagStore + OcrStore + BrainStore,
{
    /// Create the pass over `store`.
    pub fn new(store: &'a S) -> Self {
        Self { store }
    }

    /// Rebuild the BRAIN layer: entities, events, and rollups.
    pub fn run(&self) -> Result<BrainReport> {
        let facts = self.collect_facts()?;
        self.store.clear_brain()?;

        let entities = self.resolve_place_entities(&facts)?;
        let assets = self.resolve_asset_entities(&facts)?;
        let home = home_place(&facts);
        let clusters = cluster_events(&facts, home.as_deref());
        let events = self.write_events(&clusters, home.as_deref(), &entities)?;
        let rollups =
            self.write_rollups(&facts, &events)? + self.write_place_rollups(&facts, &entities)?;

        Ok(BrainReport {
            entities: (entities.len() + assets) as u64,
            events: events.len() as u64,
            rollups,
        })
    }

    /// Load every active photo's time, place, and caption words, skipping
    /// anything in a vault.
    ///
    /// Skipped whether or not the vault is open, which is stronger than the
    /// views need and deliberately so: a rollup is *written down*. A digest
    /// generated while a vault happened to be unlocked would still be sitting
    /// in the table, in prose, after it was sealed — the one place in the
    /// library where locking again could not take something back.
    /// Vaulted photos never enter the brain (Design Law 6: rollups and graph
    /// reads must not leak what is hidden).
    ///
    /// Place names pass through `place:{name}` corrections here, at the
    /// source — so entities, home detection, clustering, event titles, and
    /// rollups all see the corrected name (Design Law 10: the correction
    /// re-applies on every rebuild).
    fn collect_facts(&self) -> Result<Vec<Facts>> {
        let renames = self.place_renames()?;
        let asset_members = self.asset_members()?;
        let mut out = Vec::new();
        for photo in self.store.list_active()? {
            if photo.is_vaulted() {
                continue;
            }
            let place = self
                .store
                .get_location(photo.id)?
                .and_then(|l| l.place_name)
                .map(|name| renames.get(&name).cloned().unwrap_or(name));
            // Tags first: they are structured, high-precision labels, where a
            // caption is prose to mine for nouns. On a real library this is
            // the difference between "often in frame: utility pole, power
            // lines" and "often in frame: solid, gray".
            let tags = self.store.tags_for(photo.id)?;
            let fieldwork = tags.iter().any(|t| crate::tagger::is_fieldwork(&t.tag));
            let mut words: Vec<String> = tags.into_iter().map(|t| t.tag).collect();
            if let Some(caption) = self.store.captions_for(photo.id)?.first() {
                // A placeholder captioner describes colours, not content.
                // Letting that into a summary would dress up a stand-in as an
                // observation about the owner's life.
                if !crate::is_stand_in(&caption.model) {
                    words.extend(caption_words(&caption.text));
                }
            }
            // What this photo is a photo *of*, when the thing wrote its name
            // down: read from the text the OCR pass already stored — unless
            // the owner has said otherwise, in which case their word is the
            // fact and recognition does not get a second vote (Design Law 10).
            let assets = match asset_members.get(&photo.id) {
                Some(owner_says) => owner_says.clone(),
                None => {
                    let text: Vec<String> = self
                        .store
                        .ocr_for(photo.id)?
                        .into_iter()
                        .map(|r| r.text)
                        .collect();
                    let mut found = crate::assets::identifiers(&text);
                    // The file's own name, when it is a name and not a
                    // camera's counter. A ticket number lives nowhere else:
                    // the capture app never burnt it into the pixels, so
                    // without this the two halves of a job — the before and
                    // the after — are two unrelated photographs.
                    let file_name = photo
                        .file_path
                        .rsplit(['/', '\\'])
                        .next()
                        .unwrap_or(&photo.file_path);
                    if let Some(ticket) = crate::assets::from_filename(file_name) {
                        if !found.contains(&ticket) {
                            found.push(ticket);
                        }
                    }
                    found
                }
            };

            out.push(Facts {
                id: photo.id,
                taken: photo.taken_at.map(|t| t.0),
                place,
                words,
                fieldwork,
                assets,
            });
        }
        out.sort_by_key(|f| (f.taken.is_none(), f.taken));
        Ok(out)
    }

    /// `place:{name}` corrections, folded oldest-first so the latest wins.
    fn place_renames(&self) -> Result<HashMap<String, String>> {
        let mut map = HashMap::new();
        for c in self.store.corrections_for("place:")? {
            let Some(original) = c.target.strip_prefix("place:") else {
                continue;
            };
            let label = c
                .after_json
                .as_deref()
                .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
                .and_then(|v| v["label"].as_str().map(str::to_string));
            if let Some(label) = label {
                map.insert(original.to_string(), label);
            }
        }
        Ok(map)
    }

    /// `asset:{label}` corrections, folded oldest-first so the latest wins.
    ///
    /// Renaming is also how two assets become one: a 213 misread as a 273
    /// makes a second pole out of one, and correcting `asset:index 273` to
    /// "index 213" pours its photos back into the pole they belong to.
    fn asset_renames(&self) -> Result<HashMap<String, String>> {
        let mut map = HashMap::new();
        for c in self.store.corrections_for("asset:")? {
            let Some(original) = c.target.strip_prefix("asset:") else {
                continue;
            };
            let label = c
                .after_json
                .as_deref()
                .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
                .and_then(|v| v["label"].as_str().map(str::to_string));
            if let Some(label) = label {
                map.insert(original.to_string(), label);
            }
        }
        Ok(map)
    }

    /// `asset-photo:{photo_id}` corrections: what the owner says a photo is
    /// of, replacing what was read off it.
    ///
    /// The whole list, not a diff, because that is the sentence a person
    /// actually says — "this is pole 213", or "this is not a pole at all" —
    /// and because a list is idempotent across the rebuilds that follow.
    fn asset_members(&self) -> Result<HashMap<PhotoId, Vec<crate::assets::AssetId>>> {
        let mut map = HashMap::new();
        for c in self.store.corrections_for("asset-photo:")? {
            let Some(photo) = c
                .target
                .strip_prefix("asset-photo:")
                .and_then(|s| s.parse::<i64>().ok())
            else {
                continue;
            };
            let Some(labels) = c
                .after_json
                .as_deref()
                .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
                .and_then(|v| v["assets"].as_array().cloned())
            else {
                continue;
            };
            let assets = labels
                .iter()
                .filter_map(|l| l.as_str())
                .filter_map(crate::assets::AssetId::parse)
                .collect();
            map.insert(PhotoId(photo), assets);
        }
        Ok(map)
    }

    /// `event:{time_start_ms}` corrections, folded oldest-first.
    fn event_titles(&self) -> Result<HashMap<i64, String>> {
        let mut map = HashMap::new();
        for c in self.store.corrections_for("event:")? {
            let Some(start) = c
                .target
                .strip_prefix("event:")
                .and_then(|s| s.parse::<i64>().ok())
            else {
                continue;
            };
            let title = c
                .after_json
                .as_deref()
                .and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok())
                .and_then(|v| v["title"].as_str().map(str::to_string));
            if let Some(title) = title {
                map.insert(start, title);
            }
        }
        Ok(map)
    }

    /// Recurring places become `place` entities with per-photo appearances.
    fn resolve_place_entities(&self, facts: &[Facts]) -> Result<HashMap<String, EntityId>> {
        let mut by_place: BTreeMap<&str, Vec<&Facts>> = BTreeMap::new();
        for f in facts {
            if let Some(place) = &f.place {
                by_place.entry(place).or_default().push(f);
            }
        }

        let mut entities = HashMap::new();
        for (place, photos) in by_place {
            let days = photos
                .iter()
                .filter_map(|f| f.taken.map(day_key))
                .collect::<HashSet<_>>()
                .len();
            if photos.len() < MIN_PLACE_PHOTOS || days < MIN_PLACE_DAYS {
                continue;
            }
            let id = self.store.put_entity(EntityKind::Place, place)?;
            for f in &photos {
                // GPS-grounded: the photo really was taken there.
                self.store.add_appearance(id, f.id, 1.0)?;
            }
            entities.insert(place.to_string(), id);
        }
        Ok(entities)
    }

    /// Identified equipment becomes an `object` entity: one asset, however
    /// many times it was photographed.
    ///
    /// Unlike a place, a single sighting counts. A pole photographed once is
    /// still that pole, and "show me pole 4471" should find the one photo of
    /// it — the identifier is evidence in a way that proximity to a city is
    /// not. What protects this from OCR noise is the parser (§`assets`), not a
    /// threshold here.
    fn resolve_asset_entities(&self, facts: &[Facts]) -> Result<usize> {
        let renames = self.asset_renames()?;
        let mut by_asset: BTreeMap<String, Vec<&Facts>> = BTreeMap::new();
        for f in facts {
            for asset in &f.assets {
                let label = asset.label();
                let label = renames.get(&label).cloned().unwrap_or(label);
                by_asset.entry(label).or_default().push(f);
            }
        }
        let count = by_asset.len();
        for (label, photos) in by_asset {
            let id = self.store.put_entity(EntityKind::Object, &label)?;
            for f in photos {
                self.store.add_appearance(id, f.id, 1.0)?;
            }
        }
        Ok(count)
    }

    /// Write detected clusters as events; returns `(event title, photo ids,
    /// kind, start, end)` for rollup generation.
    fn write_events(
        &self,
        clusters: &[Cluster<'_>],
        home: Option<&str>,
        entities: &HashMap<String, EntityId>,
    ) -> Result<Vec<WrittenEvent>> {
        let titles = self.event_titles()?;
        let mut out = Vec::new();
        for cluster in clusters {
            let Some(kind) = classify(cluster, home) else {
                continue;
            };
            let (start, end) = (cluster.start(), cluster.end());
            // The owner's title (a correction keyed by the cluster's stable
            // start time) beats the generated one.
            let title = match titles.get(&start) {
                Some(t) => t.clone(),
                None => match (kind, cluster.place.as_deref()) {
                    (EventKind::Trip, Some(place)) => format!("Trip to {place}"),
                    (EventKind::Job, Some(place)) => {
                        format!("Work in {place} — {}", fmt_date(start))
                    }
                    (EventKind::Job, None) => format!("Work — {}", fmt_date(start)),
                    (_, Some(place)) => format!("{} — {place}", fmt_date(start)),
                    (_, None) => fmt_date(start),
                },
            };
            let members: Vec<EntityId> = cluster
                .place
                .as_deref()
                .and_then(|p| entities.get(p))
                .into_iter()
                .copied()
                .collect();
            let id = self.store.put_event(
                kind,
                &title,
                Timestamp(start),
                Timestamp(end),
                cluster.place.as_deref(),
                &members,
            )?;
            out.push(WrittenEvent {
                id,
                kind,
                title,
                start,
                end,
                place: cluster.place.clone(),
                photos: cluster.photos.iter().map(|f| f.id).collect(),
                words: cluster
                    .photos
                    .iter()
                    .flat_map(|f| f.words.iter().cloned())
                    .collect(),
            });
        }
        Ok(out)
    }

    /// Month, year, and event rollups (Tier 1). Deterministic templates over
    /// real stats — a later LLM pass can rewrite the prose without touching
    /// the numbers.
    fn write_rollups(&self, facts: &[Facts], events: &[WrittenEvent]) -> Result<u64> {
        let mut written = 0u64;

        // Per event.
        for e in events {
            let terms = top_terms(e.words.iter().map(String::as_str), TOP_TERMS);
            let mut summary = format!(
                "{} — {} · {} photos.",
                e.title,
                fmt_range(e.start, e.end),
                e.photos.len()
            );
            if !terms.is_empty() {
                summary.push_str(&format!(" Often in frame: {}.", terms.join(", ")));
            }
            let stats = serde_json::json!({
                "kind": e.kind.as_str(),
                "photos": e.photos.len(),
                "place": e.place,
                "time_start": e.start,
                "time_end": e.end,
            });
            self.store.put_rollup(
                RollupScope::Event,
                &e.id.0.to_string(),
                &summary,
                &stats.to_string(),
            )?;
            written += 1;
        }

        // Per month and per year, from dated photos.
        let mut months: BTreeMap<String, Vec<&Facts>> = BTreeMap::new();
        let mut years: BTreeMap<i32, Vec<&Facts>> = BTreeMap::new();
        for f in facts {
            if let Some(ms) = f.taken {
                months.entry(month_key(ms)).or_default().push(f);
                years.entry(day_key(ms).0).or_default().push(f);
            }
        }

        for (key, photos) in &months {
            let month_events: Vec<&WrittenEvent> = events
                .iter()
                .filter(|e| month_key(e.start) == *key)
                .collect();
            let (summary, stats) =
                scope_digest(&month_label(key), photos, &month_events, TOP_TERMS);
            self.store
                .put_rollup(RollupScope::Month, key, &summary, &stats)?;
            written += 1;
        }

        for (year, photos) in &years {
            let year_events: Vec<&WrittenEvent> = events
                .iter()
                .filter(|e| day_key(e.start).0 == *year)
                .collect();
            let (summary, stats) = scope_digest(&year.to_string(), photos, &year_events, TOP_TERMS);
            self.store
                .put_rollup(RollupScope::Year, &year.to_string(), &summary, &stats)?;
            written += 1;
        }

        Ok(written)
    }

    /// Per-place rollups over each resolved place entity.
    fn write_place_rollups(
        &self,
        facts: &[Facts],
        entities: &HashMap<String, EntityId>,
    ) -> Result<u64> {
        let mut written = 0u64;
        for (place, id) in entities {
            let photos: Vec<&Facts> = facts
                .iter()
                .filter(|f| f.place.as_deref() == Some(place))
                .collect();
            let dated: Vec<i64> = photos.iter().filter_map(|f| f.taken).collect();
            let days = dated.iter().map(|&ms| day_key(ms)).collect::<HashSet<_>>();
            let mut summary = format!("{place} — {} photos", photos.len());
            if !days.is_empty() {
                summary.push_str(&format!(" across {} days", days.len()));
            }
            if let (Some(&first), Some(&last)) = (dated.iter().min(), dated.iter().max()) {
                summary.push_str(&format!(", {}", fmt_range(first, last)));
            }
            summary.push('.');
            let stats = serde_json::json!({
                "photos": photos.len(),
                "days": days.len(),
            });
            self.store.put_rollup(
                RollupScope::Place,
                &id.0.to_string(),
                &summary,
                &stats.to_string(),
            )?;
            written += 1;
        }
        Ok(written)
    }
}

/// An event as written, with what rollups need to describe it.
struct WrittenEvent {
    id: tessera_core::EventId,
    kind: EventKind,
    title: String,
    start: i64,
    end: i64,
    place: Option<String>,
    photos: Vec<PhotoId>,
    words: Vec<String>,
}

/// The place seen on the most distinct days — the trip detector's "home" anchor.
fn home_place(facts: &[Facts]) -> Option<String> {
    let mut days_by_place: HashMap<&str, HashSet<(i32, u16)>> = HashMap::new();
    for f in facts {
        if let (Some(place), Some(ms)) = (&f.place, f.taken) {
            days_by_place.entry(place).or_default().insert(day_key(ms));
        }
    }
    days_by_place
        .into_iter()
        .max_by_key(|(place, days)| (days.len(), std::cmp::Reverse(*place)))
        .map(|(place, _)| place.to_string())
}

/// Split dated photos into sessions on time gaps, then merge same-place
/// *away* neighbors into multi-day clusters (how a trip's daily bursts
/// reconnect). Home sessions never merge — a party at home the day after
/// ordinary home photos must stay its own cluster.
fn cluster_events<'a>(facts: &'a [Facts], home: Option<&str>) -> Vec<Cluster<'a>> {
    let dated: Vec<&Facts> = facts.iter().filter(|f| f.taken.is_some()).collect();

    let mut sessions: Vec<Vec<&Facts>> = Vec::new();
    for f in dated {
        match sessions.last_mut() {
            Some(session)
                if f.taken.unwrap_or(0) - session.last().and_then(|l| l.taken).unwrap_or(0)
                    <= SESSION_GAP_MS =>
            {
                session.push(f);
            }
            _ => sessions.push(vec![f]),
        }
    }

    let mut clusters: Vec<Cluster<'_>> = Vec::new();
    for session in sessions {
        let place = majority_place(&session);
        match clusters.last_mut() {
            Some(prev)
                if prev.place.is_some()
                    && prev.place == place
                    && prev.place.as_deref() != home
                    && session.first().and_then(|f| f.taken).unwrap_or(0) - prev.end()
                        <= TRIP_MERGE_GAP_MS =>
            {
                prev.photos.extend(session);
            }
            _ => clusters.push(Cluster {
                photos: session,
                place,
            }),
        }
    }
    clusters
}

/// The most common non-null place in a session, if any.
fn majority_place(photos: &[&Facts]) -> Option<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for f in photos {
        if let Some(p) = &f.place {
            *counts.entry(p).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .max_by_key(|&(place, n)| (n, std::cmp::Reverse(place)))
        .map(|(place, _)| place.to_string())
}

/// Decide whether a cluster is a confident event (precision over delight):
/// multi-day away from home = trip; a dense single day = gathering; anything
/// weaker stays silent.
fn classify(cluster: &Cluster<'_>, home: Option<&str>) -> Option<EventKind> {
    let days = cluster.distinct_days();
    let away = cluster.place.is_some() && cluster.place.as_deref() != home;

    // What the photos are of decides what the day was. A cluster full of
    // poles, transformers and bucket trucks is work, whether it ran for an
    // afternoon or a week — calling it a "gathering" describes the owner's
    // job as a social occasion.
    let working = cluster.photos.iter().filter(|f| f.fieldwork).count();
    if !cluster.photos.is_empty()
        && working as f64 / cluster.photos.len() as f64 >= JOB_FIELDWORK_SHARE
        && cluster.photos.len() >= MIN_TRIP_PHOTOS
    {
        return Some(EventKind::Job);
    }

    if days >= 2 && away && cluster.photos.len() >= MIN_TRIP_PHOTOS {
        Some(EventKind::Trip)
    } else if days == 1 && cluster.photos.len() >= MIN_GATHERING_PHOTOS {
        Some(EventKind::Gathering)
    } else {
        None
    }
}

/// Shared month/year digest: photo count, day count, places, events, terms.
fn scope_digest(
    label: &str,
    photos: &[&Facts],
    events: &[&WrittenEvent],
    top_n: usize,
) -> (String, String) {
    let days = photos
        .iter()
        .filter_map(|f| f.taken.map(day_key))
        .collect::<HashSet<_>>()
        .len();
    let mut place_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for f in photos {
        if let Some(p) = &f.place {
            *place_counts.entry(p).or_default() += 1;
        }
    }
    let mut places: Vec<(&str, usize)> = place_counts.into_iter().collect();
    places.sort_by_key(|&(place, n)| (std::cmp::Reverse(n), place));
    let terms = top_terms(
        photos
            .iter()
            .flat_map(|f| f.words.iter().map(String::as_str)),
        top_n,
    );

    let mut summary = format!("{label} — {} photos across {days} days.", photos.len());
    if !places.is_empty() {
        let names: Vec<&str> = places.iter().take(3).map(|&(p, _)| p).collect();
        summary.push_str(&format!(" Places: {}.", names.join(", ")));
    }
    if !events.is_empty() {
        let titles: Vec<&str> = events.iter().take(3).map(|e| e.title.as_str()).collect();
        summary.push_str(&format!(" Events: {}.", titles.join("; ")));
    }
    if !terms.is_empty() {
        summary.push_str(&format!(" Often in frame: {}.", terms.join(", ")));
    }

    let stats = serde_json::json!({
        "photos": photos.len(),
        "days": days,
        "places": places.iter().take(5).map(|&(p, n)| serde_json::json!({ "place": p, "photos": n })).collect::<Vec<_>>(),
        "events": events.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
        "top_terms": terms,
    });
    (summary, stats.to_string())
}

/// Meaningful lowercase words from a caption.
pub(crate) fn caption_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() >= 3 && !STOPWORDS.contains(w))
        .map(str::to_string)
        .collect()
}

/// The `n` most frequent words appearing at least twice, ties alphabetical.
pub(crate) fn top_terms<'a>(words: impl Iterator<Item = &'a str>, n: usize) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for w in words {
        *counts.entry(w).or_default() += 1;
    }
    let mut ranked: Vec<(&str, usize)> = counts.into_iter().filter(|&(_, c)| c >= 2).collect();
    ranked.sort_by_key(|&(w, c)| (std::cmp::Reverse(c), w));
    ranked
        .into_iter()
        .take(n)
        .map(|(w, _)| w.to_string())
        .collect()
}

// ---------------------------------------------------------------------------
// Date helpers (ms epoch → calendar)
// ---------------------------------------------------------------------------

pub(crate) fn datetime(ms: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(ms.div_euclid(1000)).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// `(year, ordinal-day)` — a calendar-day identity.
pub(crate) fn day_key(ms: i64) -> (i32, u16) {
    let dt = datetime(ms);
    (dt.year(), dt.ordinal())
}

/// `"2025-03"`.
fn month_key(ms: i64) -> String {
    let dt = datetime(ms);
    format!("{:04}-{:02}", dt.year(), dt.month() as u8)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn month_name(ms: i64) -> &'static str {
    MONTHS[datetime(ms).month() as usize - 1]
}

/// `"March 2025"` label from a `"2025-03"` key.
fn month_label(key: &str) -> String {
    let (year, month) = key.split_once('-').unwrap_or((key, "1"));
    let idx = month.parse::<usize>().unwrap_or(1).clamp(1, 12) - 1;
    format!("{} {year}", MONTHS[idx])
}

/// `"Mar 14, 2025"`.
pub(crate) fn fmt_date(ms: i64) -> String {
    let dt = datetime(ms);
    format!("{} {}, {}", month_name(ms), dt.day(), dt.year())
}

/// `"Mar 14–16, 2025"` / `"Mar 30 – Apr 2, 2025"` / `"Dec 30, 2024 – Jan 2, 2025"`.
pub(crate) fn fmt_range(start: i64, end: i64) -> String {
    let (a, b) = (datetime(start), datetime(end));
    if (a.year(), a.month(), a.day()) == (b.year(), b.month(), b.day()) {
        fmt_date(start)
    } else if a.year() == b.year() && a.month() == b.month() {
        format!(
            "{} {}–{}, {}",
            month_name(start),
            a.day(),
            b.day(),
            a.year()
        )
    } else if a.year() == b.year() {
        format!(
            "{} {} – {} {}, {}",
            month_name(start),
            a.day(),
            month_name(end),
            b.day(),
            a.year()
        )
    } else {
        format!("{} – {}", fmt_date(start), fmt_date(end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_formatting() {
        // 2025-03-14 12:00 UTC and friends.
        let mar14: i64 = 1_741_953_600_000;
        let day = 86_400_000;
        assert_eq!(fmt_date(mar14), "Mar 14, 2025");
        assert_eq!(fmt_range(mar14, mar14 + 2 * day), "Mar 14–16, 2025");
        assert_eq!(fmt_range(mar14, mar14 + 20 * day), "Mar 14 – Apr 3, 2025");
        assert_eq!(month_key(mar14), "2025-03");
        assert_eq!(month_label("2025-03"), "Mar 2025");
    }

    #[test]
    fn caption_word_filtering() {
        let words = caption_words("A large dog runs with the ball in this image.");
        assert!(words.contains(&"dog".to_string()));
        assert!(words.contains(&"ball".to_string()));
        assert!(!words.contains(&"image".to_string()));
        assert!(!words.contains(&"the".to_string()));
    }

    #[test]
    fn top_terms_require_repetition() {
        let words = ["dog", "dog", "truck", "truck", "truck", "once"];
        let terms = top_terms(words.into_iter(), 4);
        assert_eq!(terms, vec!["truck".to_string(), "dog".to_string()]);
    }
}
