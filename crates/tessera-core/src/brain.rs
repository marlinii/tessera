//! The BRAIN layer — entities, events, and rollups (spec §7.1, Pass 4).
//!
//! Like [`crate::vector`] and [`crate::caption`], this trait is deliberately
//! AI-free: it stores the knowledge graph that `tessera-ai`'s cross-photo pass
//! derives. Reads follow the tiered contract (spec §7.2): rollups are Tier 1
//! (one row answers "tell me about my 2024"), the graph is Tier 2.

use serde::Serialize;

use crate::error::{Error, Result};
use crate::model::{PhotoId, Timestamp};

/// Identifies an [`Entity`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
pub struct EntityId(pub i64);

/// Identifies an [`Event`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
pub struct EventId(pub i64);

/// What kind of thing an entity is (spec §7.1 `entity.kind`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Person,
    Pet,
    Vehicle,
    Place,
    Object,
    Org,
}

impl EntityKind {
    /// The stable string stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            EntityKind::Person => "person",
            EntityKind::Pet => "pet",
            EntityKind::Vehicle => "vehicle",
            EntityKind::Place => "place",
            EntityKind::Object => "object",
            EntityKind::Org => "org",
        }
    }

    /// Parse the stored string form.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "person" => EntityKind::Person,
            "pet" => EntityKind::Pet,
            "vehicle" => EntityKind::Vehicle,
            "place" => EntityKind::Place,
            "object" => EntityKind::Object,
            "org" => EntityKind::Org,
            other => return Err(Error::InvalidData(format!("unknown entity kind: {other}"))),
        })
    }
}

/// What kind of happening an event is (spec §7.1 `event.kind`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Trip,
    Gathering,
    Job,
    Milestone,
}

impl EventKind {
    /// The stable string stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Trip => "trip",
            EventKind::Gathering => "gathering",
            EventKind::Job => "job",
            EventKind::Milestone => "milestone",
        }
    }

    /// Parse the stored string form.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "trip" => EventKind::Trip,
            "gathering" => EventKind::Gathering,
            "job" => EventKind::Job,
            "milestone" => EventKind::Milestone,
            other => return Err(Error::InvalidData(format!("unknown event kind: {other}"))),
        })
    }
}

/// The scope a rollup summarizes (spec §7.1 `rollup.scope`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RollupScope {
    Person,
    Place,
    Month,
    Year,
    Event,
}

impl RollupScope {
    /// The stable string stored in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            RollupScope::Person => "person",
            RollupScope::Place => "place",
            RollupScope::Month => "month",
            RollupScope::Year => "year",
            RollupScope::Event => "event",
        }
    }

    /// Parse the stored string form.
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "person" => RollupScope::Person,
            "place" => RollupScope::Place,
            "month" => RollupScope::Month,
            "year" => RollupScope::Year,
            "event" => RollupScope::Event,
            other => return Err(Error::InvalidData(format!("unknown rollup scope: {other}"))),
        })
    }
}

/// A resolved thing that recurs across photos (spec §6 Pass 4 entity resolution).
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Entity {
    /// The entity's id.
    pub id: EntityId,
    /// What kind of thing it is.
    pub kind: EntityKind,
    /// Display label (e.g. a place name).
    pub label: String,
    /// Linked contact, once connectors exist (spec §15).
    pub contact_id: Option<String>,
}

/// A detected happening: a contiguous cluster of photos in time and place.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Event {
    /// The event's id.
    pub id: EventId,
    /// What kind of happening it is.
    pub kind: EventKind,
    /// Human title (e.g. `"Trip to Nashville"`).
    pub title: String,
    /// First photo's capture time.
    pub time_start: Timestamp,
    /// Last photo's capture time.
    pub time_end: Timestamp,
    /// Where it happened, when known.
    pub place: Option<String>,
    /// Entities present (ids), stored as JSON in the database.
    pub member_entities: Vec<EntityId>,
}

/// A pre-written Tier 1 digest (spec §7.2): one row answers a whole scope.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Rollup {
    /// What the digest covers.
    pub scope: RollupScope,
    /// Scope key: `"2024"`, `"2024-03"`, an event id, an entity id.
    pub scope_id: String,
    /// The human-readable digest.
    pub summary_text: String,
    /// Machine-readable stats backing the digest (JSON).
    pub stats_json: String,
    /// When the rollup was (re)generated.
    pub updated_at: Timestamp,
}

/// An entity with the facts a list of them needs.
///
/// Four hundred poles listed as "label · 1 photo" is four hundred rows that
/// look alike, and a filter box only helps someone who already knows what
/// they are looking for. Where a thing was last seen, and when, is what turns
/// that list into a day's work or a town's worth of poles.
#[derive(Clone, PartialEq, Debug)]
pub struct EntityTally {
    /// The thing itself.
    pub entity: Entity,
    /// How many photos of it the owner can see.
    pub photos: u64,
    /// When it was last photographed, by capture time where there is one.
    pub last_seen: Option<Timestamp>,
    /// Where it was when it was last photographed, if that photo knew.
    pub place: Option<String>,
}

/// A stored correction — user signal the passes fold back in (Design Law 10).
///
/// Targets are **content-addressed** so they survive wipe-and-rebuild (row
/// ids are regenerated every Pass 4 run): `place:{original_name}` renames a
/// place wherever it appears, `event:{time_start_ms}` retitles the event
/// whose cluster starts then, `person:{cluster_id}` records a face label
/// (cluster ids are stable — clustering never reassigns).
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Correction {
    /// Row id.
    pub id: i64,
    /// What the correction applies to (content-addressed, see above).
    pub target: String,
    /// The value being corrected, as JSON, when known.
    pub before_json: Option<String>,
    /// The corrected value, as JSON.
    pub after_json: Option<String>,
    /// Who corrected: `"owner"` for the GUI, an agent name over MCP.
    pub user: Option<String>,
    /// When the correction was recorded.
    pub created_at: Timestamp,
}

/// Correction targets only the owner's own screen may write.
///
/// Each is undone by more than deleting a row — undoing `face:` puts a face
/// back into a person, `faces:` takes confirmation away, `person:` settles
/// a name, `suggestion:` empties an album, `rescue:` trashes a photo,
/// `sensitivity:` puts a photo's tier back — so a correction written by
/// anyone else would be an instruction the owner carries out by pressing
/// undo. An agent's `record_correction` and the generic corrections route
/// refuse them: the face layer changes only by the owner's hand, or a
/// granted agent's face tool (Design Law 7), and what is held back from
/// sharing only by the owner's (Design Law 6).
pub const OWNER_ONLY_CORRECTIONS: &[&str] = &[
    "person:",
    "face:",
    "faces:",
    "suggestion:",
    "rescue:",
    "sensitivity:",
];

/// Whether `target` is one of [`OWNER_ONLY_CORRECTIONS`].
pub fn owner_only_correction(target: &str) -> bool {
    let target = target.trim_start().to_ascii_lowercase();
    OWNER_ONLY_CORRECTIONS
        .iter()
        .any(|prefix| target.starts_with(prefix))
}

/// The target of the owner's word on a photo's sensitivity tier.
pub fn sensitivity_target(photo: crate::model::PhotoId) -> String {
    format!("sensitivity:{}", photo.0)
}

/// Storage for the derived knowledge graph. Pass 4 regenerates this layer, so
/// writes are wipe-and-rebuild ([`BrainStore::clear_brain`] then inserts);
/// user-authored data never lives here.
pub trait BrainStore {
    /// Wipe all derived rows (entities, appearances, events, rollups) ahead of
    /// a Pass 4 rebuild. Corrections are user signal and are never cleared.
    fn clear_brain(&self) -> Result<()>;

    /// Insert an entity, returning its id.
    fn put_entity(&self, kind: EntityKind, label: &str) -> Result<EntityId>;

    /// Record that an entity appears in a photo.
    fn add_appearance(&self, entity: EntityId, photo: PhotoId, confidence: f32) -> Result<()>;

    /// Insert an event, returning its id.
    fn put_event(
        &self,
        kind: EventKind,
        title: &str,
        time_start: Timestamp,
        time_end: Timestamp,
        place: Option<&str>,
        member_entities: &[EntityId],
    ) -> Result<EventId>;

    /// Upsert a rollup for `(scope, scope_id)`.
    fn put_rollup(
        &self,
        scope: RollupScope,
        scope_id: &str,
        summary: &str,
        stats: &str,
    ) -> Result<()>;

    /// All entities, optionally filtered by kind, ordered by label.
    fn list_entities(&self, kind: Option<EntityKind>) -> Result<Vec<Entity>>;

    /// Photos an entity appears in, newest capture first.
    fn entity_photos(&self, entity: EntityId) -> Result<Vec<PhotoId>>;

    /// Entities with how many visible photos each has, most first.
    ///
    /// Counted in one query rather than by walking each entity's photos: a
    /// library with ten thousand poles would otherwise cost ten thousand
    /// round trips to draw a list, which is how a list that was instant at
    /// four hundred becomes a page that hangs.
    ///
    /// `kind` and `like` narrow it; a photo in the vault is not counted, so
    /// an entity only the vault knows about does not appear at all.
    fn entity_photo_counts(
        &self,
        kind: Option<EntityKind>,
        like: Option<&str>,
        limit: usize,
    ) -> Result<Vec<EntityTally>>;

    /// The things a photo was found to be a photo of.
    ///
    /// The other direction of the same fact, and the one the owner needs in
    /// front of a photo: "this is pole 273" is only correctable if it is
    /// visible next to the photo it was read from.
    fn photo_entities(&self, photo: PhotoId) -> Result<Vec<Entity>>;

    /// All events, most recent first.
    fn list_events(&self) -> Result<Vec<Event>>;

    /// One event by id.
    fn get_event(&self, event: EventId) -> Result<Option<Event>>;

    /// The rollup for `(scope, scope_id)`, if generated.
    fn get_rollup(&self, scope: RollupScope, scope_id: &str) -> Result<Option<Rollup>>;

    /// All rollups in a scope, ordered by scope key descending (newest first).
    fn list_rollups(&self, scope: RollupScope) -> Result<Vec<Rollup>>;

    /// Record a correction (Design Law 10). Never cleared by rebuilds.
    fn record_correction(
        &self,
        target: &str,
        before_json: Option<&str>,
        after_json: Option<&str>,
        user: Option<&str>,
    ) -> Result<i64>;

    /// Corrections whose target starts with `prefix`, oldest first — so a
    /// later correction to the same target wins when folded in order.
    fn corrections_for(&self, prefix: &str) -> Result<Vec<Correction>>;

    /// The most recent corrections, newest first (the owner's review view).
    fn list_corrections(&self, limit: usize) -> Result<Vec<Correction>>;

    /// Withdraw a correction. `false` if there was no such row.
    ///
    /// Design Law 10 says a rebuild never clears a correction, and this is
    /// not a rebuild: it is the owner taking back something they said. What
    /// is left is what recognition read in the first place, because the
    /// remaining corrections are folded from scratch every time — so undoing
    /// is deleting the sentence, not writing a contradicting one.
    ///
    /// Owner-only. There is no MCP tool for it: an agent may propose a
    /// correction and the owner may withdraw it, never the other way round.
    fn delete_correction(&self, id: i64) -> Result<bool>;
}
