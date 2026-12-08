//! Exports (spec §13.2): what the library knows, written out.
//!
//! An export is a folder:
//!
//! | file | what it is |
//! |---|---|
//! | `captions.jsonl` | a photo and its description, one a line — for tuning a vision model |
//! | `graph.jsonld` | places, things, events, periods and the photos they hold — for retrieval and other tools |
//! | `questions.jsonl` | questions and answers written from the graph — for tuning a small model to know this library |
//! | `corrections.jsonl` | what the owner put right — for retraining the passes |
//! | `receipts.jsonl` | the hub's signed receipt for each photo |
//! | `images/` | the originals of the captioned photos, when asked for, named by content hash |
//! | `manifest.json`, `manifest.sig` | what is here, and the hub's signature over it |
//!
//! The rules (§13.2, Design Laws 6 and 7), kept here and nowhere else:
//!
//! - A photo in a vault is never exported — open or closed.
//! - A sensitive photo is exported only when the owner says so. While any
//!   is held back, a summary that was written over it (an event's, a
//!   month's, a place's) is held back too: a digest of a photo is the
//!   photo, in part.
//! - Nothing of the face layer is written: no person, no name, no
//!   correction about one.
//! - A picture a trained model generated is never written out as a photo
//!   with a description: a model trained on it would learn a made thing as
//!   a real one (Design Law 8). In the graph it stays, and says what it is.
//! - Photos are named by content hash. Folder names and file paths stay
//!   home, and so do coordinates — places go by name.
//! - The manifest is signed by the hub's key and says what use the owner
//!   allows ([`Usage`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tessera_core::{
    BrainStore, CaptionStore, EditStore, EntityKind, Error, Photo, PhotoId, PhotoStore, Receipt,
    ReceiptStore, Result, RollupScope, SensitivityTier, TagStore, Timestamp,
};

use crate::sign::{self, Signer};

/// What an export's manifest says it is.
pub const FORMAT: &str = "tessera/export/1";
const MANIFEST: &str = "manifest.json";
const SIGNATURE: &str = "manifest.sig";
const IMAGES: &str = "images";

/// Everything an export reads.
pub trait Source:
    PhotoStore + CaptionStore + BrainStore + TagStore + ReceiptStore + EditStore
{
}
impl<T: PhotoStore + CaptionStore + BrainStore + TagStore + ReceiptStore + EditStore> Source for T {}

/// One of the datasets an export can hold.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Photo–description pairs.
    Captions,
    /// The knowledge graph.
    Graph,
    /// Questions and answers written from the graph.
    Questions,
    /// The owner's corrections.
    Corrections,
    /// The hub's receipts.
    Receipts,
}

impl Kind {
    /// Every kind, in the order they are written.
    pub const ALL: [Kind; 5] = [
        Kind::Captions,
        Kind::Graph,
        Kind::Questions,
        Kind::Corrections,
        Kind::Receipts,
    ];

    /// The file this kind is written to.
    pub fn file(self) -> &'static str {
        match self {
            Kind::Captions => "captions.jsonl",
            Kind::Graph => "graph.jsonld",
            Kind::Questions => "questions.jsonl",
            Kind::Corrections => "corrections.jsonl",
            Kind::Receipts => "receipts.jsonl",
        }
    }
}

/// The use the owner allows of an export (spec §14.1, "consent-wrapped").
/// Signed with the manifest, so it travels with the data and cannot be
/// quietly dropped from it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Usage {
    /// For the owner alone.
    #[default]
    OwnerOnly,
    /// May be looked at by whoever it is given to, and nothing more.
    ViewOnly,
    /// For the owner's family and their own use.
    FamilyUse,
    /// May be used, but not to train a model.
    NoTraining,
}

/// What to export.
#[derive(Clone, Debug)]
pub struct Options {
    /// Which datasets. Empty means all of them.
    pub kinds: Vec<Kind>,
    /// Whether sensitive photos go too. Off unless the owner says.
    pub include_sensitive: bool,
    /// Whether the originals of captioned photos are copied in.
    pub pictures: bool,
    /// The use allowed.
    pub usage: Usage,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            kinds: Kind::ALL.to_vec(),
            include_sensitive: false,
            pictures: false,
            usage: Usage::default(),
        }
    }
}

/// One file of an export, as its manifest lists it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct FileEntry {
    /// The file's name inside the export.
    pub name: String,
    /// How many records it holds.
    pub records: usize,
    /// Its size.
    pub bytes: u64,
    /// Its BLAKE3 hash, as hex.
    pub blake3: String,
}

/// What an export holds — the thing that is signed.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Manifest {
    /// [`FORMAT`].
    pub format: String,
    /// When it was made (UTC).
    pub made_at: String,
    /// The hub key that made and signed it, as hex.
    pub hub: String,
    /// The use the owner allows.
    pub usage: Usage,
    /// Whether sensitive photos were let in.
    pub includes_sensitive: bool,
    /// How many photos it draws on.
    pub photos: usize,
    /// How many originals are in `images/`, each named by its content hash.
    pub pictures: usize,
    /// The datasets.
    pub files: Vec<FileEntry>,
}

/// What making an export came to. Only the manifest is written down; the
/// rest is for the owner's screen.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// The signed manifest.
    pub manifest: Manifest,
    /// Sensitive photos left out.
    pub sensitive_held_back: usize,
    /// Summaries left out because a held-back photo was in them.
    pub summaries_held_back: usize,
    /// Originals that could not be copied: gone, or no longer the file
    /// that was imported.
    pub pictures_missing: usize,
    /// Datasets asked for that the library has nothing to put in yet. No
    /// file is written for one: an empty file reads as "there is nothing",
    /// when what is true is "not yet".
    pub empty: Vec<Kind>,
}

/// Write an export of `store` into `dir`, signed by `signer`.
///
/// `dir` must not exist yet, or be empty: an export is made whole, never
/// laid over another.
pub fn export<S: Source>(
    store: &S,
    signer: &Signer,
    dir: &Path,
    options: &Options,
) -> Result<Report> {
    if dir.exists() && fs::read_dir(dir).map_err(io)?.next().is_some() {
        return Err(Error::InvalidData(
            "an export goes into a folder of its own; this one already holds something".into(),
        ));
    }
    make_private_dir(dir)?;
    let kinds: Vec<Kind> = if options.kinds.is_empty() {
        Kind::ALL.to_vec()
    } else {
        Kind::ALL
            .into_iter()
            .filter(|k| options.kinds.contains(k))
            .collect()
    };

    let view = View::of(store, options.include_sensitive)?;
    let mut files = Vec::new();
    let mut report = Report {
        manifest: Manifest {
            format: FORMAT.into(),
            made_at: format!("{}Z", iso(Timestamp::now())),
            hub: signer.public_hex(),
            usage: options.usage,
            includes_sensitive: options.include_sensitive,
            photos: view.photos.len(),
            pictures: 0,
            files: Vec::new(),
        },
        sensitive_held_back: view.held.len(),
        summaries_held_back: 0,
        pictures_missing: 0,
        empty: Vec::new(),
    };

    // The graph is read once: the questions are written from it too.
    let graph = if kinds.contains(&Kind::Graph) || kinds.contains(&Kind::Questions) {
        Some(Graph::read(store, &view)?)
    } else {
        None
    };
    if let Some(g) = &graph {
        report.summaries_held_back = g.summaries_held_back;
    }
    let captions = if kinds.contains(&Kind::Captions) || kinds.contains(&Kind::Questions) {
        captions(store, &view)?
    } else {
        Vec::new()
    };

    for kind in kinds {
        let lines: Vec<Value> = match kind {
            Kind::Captions => {
                let mut lines = Vec::new();
                for c in &captions {
                    let mut line = c.line.clone();
                    if options.pictures {
                        match copy_original(c.photo, dir) {
                            Some(name) => {
                                line["image"] = json!(name);
                                report.manifest.pictures += 1;
                            }
                            None => report.pictures_missing += 1,
                        }
                    }
                    lines.push(line);
                }
                lines
            }
            Kind::Graph => {
                let g = graph.as_ref().expect("read above");
                let records = g.nodes.len() + g.photos.len();
                if records == 0 {
                    report.empty.push(kind);
                } else {
                    files.push(write(dir, kind.file(), records, &g.document())?);
                }
                continue;
            }
            Kind::Questions => questions(graph.as_ref().expect("read above"), &captions),
            Kind::Corrections => corrections(store, graph.as_ref(), &view)?,
            Kind::Receipts => {
                let mut lines = Vec::new();
                for photo in &view.photos {
                    if let Some(r) = store.get_receipt(photo.id)? {
                        lines.push(serde_json::to_value(r).map_err(json_err)?);
                    }
                }
                lines
            }
        };
        if lines.is_empty() {
            report.empty.push(kind);
            continue;
        }
        let mut body = String::new();
        for line in &lines {
            body.push_str(&line.to_string());
            body.push('\n');
        }
        files.push(write(dir, kind.file(), lines.len(), body.as_bytes())?);
    }

    report.manifest.files = files;
    let manifest = serde_json::to_vec_pretty(&report.manifest).map_err(json_err)?;
    write_private(&dir.join(MANIFEST), &manifest)?;
    write_private(
        &dir.join(SIGNATURE),
        format!("{}\n", signer.sign_hex(&manifest)).as_bytes(),
    )?;
    Ok(report)
}

/// What checking an export found.
#[derive(Clone, Debug, Serialize)]
pub struct Verified {
    /// The manifest, as read.
    pub manifest: Manifest,
    /// Everything that does not hold. Empty means the export is exactly
    /// what its hub signed.
    pub problems: Vec<String>,
}

impl Verified {
    /// Whether the export is exactly what was signed.
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }
}

/// Check an export against its own manifest and signature: the signature
/// is the named hub's, every file is the one listed, nothing was added,
/// every picture is the content its name says, every receipt is signed.
///
/// It says the export is what *its* hub signed. Whether that hub is one
/// the reader trusts is the reader's question — compare
/// [`Manifest::hub`].
pub fn verify(dir: &Path) -> Result<Verified> {
    let bytes = fs::read(dir.join(MANIFEST)).map_err(io)?;
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|e| Error::InvalidData(format!("the manifest cannot be read: {e}")))?;
    let mut problems = Vec::new();
    if manifest.format != FORMAT {
        problems.push(format!("an unknown format: {}", manifest.format));
    }
    let signature = fs::read_to_string(dir.join(SIGNATURE)).unwrap_or_default();
    if !sign::verify(&manifest.hub, &bytes, signature.trim()) {
        problems.push("the manifest's signature is not its hub's".into());
    }

    let mut listed = HashSet::from([MANIFEST.to_string(), SIGNATURE.to_string()]);
    for file in &manifest.files {
        listed.insert(file.name.clone());
        if file.name.contains(['/', '\\']) || file.name.starts_with('.') {
            problems.push(format!("{}: not a file of this export", file.name));
            continue;
        }
        match fs::read(dir.join(&file.name)) {
            Ok(body) if blake3::hash(&body).to_hex().as_str() == file.blake3 => {
                if file.name == Kind::Receipts.file() {
                    let unsigned = String::from_utf8_lossy(&body)
                        .lines()
                        .filter(|l| {
                            !serde_json::from_str::<Receipt>(l)
                                .is_ok_and(|r| sign::verify_receipt(&r))
                        })
                        .count();
                    if unsigned > 0 {
                        problems.push(format!("{unsigned} receipts are not signed by their hub"));
                    }
                }
            }
            Ok(_) => problems.push(format!("{}: changed since it was signed", file.name)),
            Err(_) => problems.push(format!("{}: missing", file.name)),
        }
    }

    let mut pictures = 0;
    for entry in fs::read_dir(dir).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == IMAGES {
            for picture in fs::read_dir(entry.path()).map_err(io)? {
                let picture = picture.map_err(io)?;
                let name = picture.file_name().to_string_lossy().into_owned();
                let stem = name.split('.').next().unwrap_or_default();
                let same = fs::read(picture.path())
                    .is_ok_and(|b| blake3::hash(&b).to_hex().as_str() == stem);
                if same {
                    pictures += 1;
                } else {
                    problems.push(format!("{IMAGES}/{name}: not the picture its name says"));
                }
            }
        } else if !listed.contains(&name) {
            problems.push(format!("{name}: not in the manifest"));
        }
    }
    if pictures != manifest.pictures {
        problems.push(format!(
            "{} pictures were signed for; {pictures} are here",
            manifest.pictures
        ));
    }
    Ok(Verified { manifest, problems })
}

// ---------------------------------------------------------------------------
// What may leave
// ---------------------------------------------------------------------------

/// The photos an export may draw on, and the ones held back from it.
struct View {
    photos: Vec<Photo>,
    ids: HashSet<PhotoId>,
    /// Sensitive photos left out — what a summary must not have been
    /// written over.
    held: Vec<Photo>,
    held_ids: HashSet<PhotoId>,
}

impl View {
    fn of<S: Source>(store: &S, include_sensitive: bool) -> Result<Self> {
        let (mut photos, mut held) = (Vec::new(), Vec::new());
        for photo in store.list_active()? {
            // In a vault, or of the vaulted tier: not here, and not counted.
            if photo.vault.is_some() || photo.sensitivity_tier == SensitivityTier::Vaulted {
                continue;
            }
            if photo.sensitivity_tier == SensitivityTier::Sensitive && !include_sensitive {
                held.push(photo);
            } else {
                photos.push(photo);
            }
        }
        Ok(Self {
            ids: photos.iter().map(|p| p.id).collect(),
            held_ids: held.iter().map(|p| p.id).collect(),
            photos,
            held,
        })
    }

    /// Whether a held-back photo was taken in `[from, to]`.
    fn held_between(&self, from: Timestamp, to: Timestamp) -> bool {
        self.held
            .iter()
            .any(|p| p.taken_at.is_some_and(|t| t >= from && t <= to))
    }

    /// Whether a held-back photo was taken in the period `key` names
    /// (`"2025"` or `"2025-03"`).
    fn held_in_period(&self, key: &str) -> bool {
        self.held
            .iter()
            .any(|p| p.taken_at.is_some_and(|t| period(t, key.len() > 4) == key))
    }
}

fn period(t: Timestamp, month: bool) -> String {
    let (y, m, _) = t.civil();
    if month {
        format!("{y:04}-{m:02}")
    } else {
        format!("{y:04}")
    }
}

// ---------------------------------------------------------------------------
// Captions
// ---------------------------------------------------------------------------

struct Captioned<'a> {
    photo: &'a Photo,
    line: Value,
    text: String,
    place: Option<String>,
}

/// Each photo that a real model described, with what else is known of it.
/// A stand-in's caption names a colour and calls it a description; it is
/// not one, and training on it would teach exactly that.
fn captions<'a, S: Source>(store: &S, view: &'a View) -> Result<Vec<Captioned<'a>>> {
    let mut out = Vec::new();
    for photo in &view.photos {
        // A generated picture is not a photo of anything.
        if store.derivation_of(photo.id)?.is_some_and(|d| d.generated) {
            continue;
        }
        let Some(caption) = store
            .captions_for(photo.id)?
            .into_iter()
            .filter(|c| !c.model.starts_with("mock") && !c.text.trim().is_empty())
            .max_by_key(|c| (c.pass_version, c.created_at))
        else {
            continue;
        };
        let place = place_of(store, photo.id)?;
        let tags: Vec<String> = store
            .tags_for(photo.id)?
            .into_iter()
            .map(|t| t.tag)
            .collect();
        let mut line = json!({
            "photo": photo.content_hash.to_hex(),
            "caption": caption.text,
            "model": caption.model,
        });
        if let Some(t) = photo.taken_at {
            line["taken_at"] = json!(iso(t));
        }
        if let Some(p) = &place {
            line["place"] = json!(p);
        }
        if !tags.is_empty() {
            line["tags"] = json!(tags);
        }
        out.push(Captioned {
            photo,
            line,
            text: caption.text,
            place,
        });
    }
    Ok(out)
}

/// A photo's place by name — town, then region — never its coordinates.
fn place_of<S: Source>(store: &S, photo: PhotoId) -> Result<Option<String>> {
    Ok(store.get_location(photo)?.and_then(|l| {
        let parts: Vec<String> = [l.place_name, l.admin_area]
            .into_iter()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }))
}

/// Copy a photo's original into the export, named by its content hash.
/// `None` when the file is gone or is no longer the file that was
/// imported: an export names content, and will not put other bytes under
/// that name.
fn copy_original(photo: &Photo, dir: &Path) -> Option<String> {
    let bytes = tessera_core::sealed::read(Path::new(&photo.file_path)).ok()?;
    let hash = photo.content_hash.to_hex();
    if blake3::hash(&bytes).to_hex().as_str() != hash {
        return None;
    }
    let ext = Path::new(&photo.file_path)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.len() <= 5 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map_or_else(|| "bin".to_string(), str::to_ascii_lowercase);
    let images = dir.join(IMAGES);
    make_private_dir(&images).ok()?;
    let name = format!("{hash}.{ext}");
    write_private(&images.join(&name), &bytes).ok()?;
    Some(format!("{IMAGES}/{name}"))
}

// ---------------------------------------------------------------------------
// The graph
// ---------------------------------------------------------------------------

/// A node of the graph with what the questions need of it.
struct Node {
    value: Value,
    /// `place`, `object`, …, `event`, `month`, `year`.
    kind: &'static str,
    name: String,
    summary: Option<String>,
}

struct Graph {
    nodes: Vec<Node>,
    photos: Vec<Value>,
    summaries_held_back: usize,
    /// Place names and event starts that are in the graph — what a
    /// correction must be about to be exported.
    places: HashSet<String>,
    events: HashSet<i64>,
}

impl Graph {
    fn read<S: Source>(store: &S, view: &View) -> Result<Self> {
        let mut g = Graph {
            nodes: Vec::new(),
            photos: Vec::new(),
            summaries_held_back: 0,
            places: HashSet::new(),
            events: HashSet::new(),
        };
        let hash_of: HashMap<PhotoId, String> = view
            .photos
            .iter()
            .map(|p| (p.id, p.content_hash.to_hex()))
            .collect();

        // Things: places, objects, and the rest — never people (Law 7).
        let mut ids = HashMap::new();
        let mut of_photo: HashMap<PhotoId, Vec<String>> = HashMap::new();
        for entity in store.list_entities(None)? {
            if entity.kind == EntityKind::Person {
                continue;
            }
            let all = store.entity_photos(entity.id)?;
            let here: Vec<PhotoId> = all
                .iter()
                .copied()
                .filter(|p| view.ids.contains(p))
                .collect();
            if here.is_empty() {
                continue;
            }
            let id = format!("tessera:{}/{}", entity.kind.as_str(), ids.len() + 1);
            ids.insert(entity.id, id.clone());
            for photo in &here {
                of_photo.entry(*photo).or_default().push(id.clone());
            }
            let mut value = json!({
                "@id": id,
                "@type": type_of(entity.kind),
                "name": entity.label,
                "photos": here.len(),
            });
            let mut summary = None;
            if let Some(rollup) = store.get_rollup(RollupScope::Place, &entity.id.0.to_string())? {
                if all.iter().any(|p| view.held_ids.contains(p)) {
                    g.summaries_held_back += 1;
                } else {
                    value["description"] = json!(rollup.summary_text);
                    summary = Some(rollup.summary_text);
                }
            }
            if entity.kind == EntityKind::Place {
                g.places.insert(entity.label.clone());
            }
            g.nodes.push(Node {
                value,
                kind: entity.kind.as_str(),
                name: entity.label,
                summary,
            });
        }

        // Events, oldest first, each with the photos taken inside it.
        let mut events = store.list_events()?;
        events.sort_by_key(|e| (e.time_start, e.id.0));
        let mut n = 0;
        for event in events {
            let within: Vec<&String> = view
                .photos
                .iter()
                .filter(|p| {
                    p.taken_at
                        .is_some_and(|t| t >= event.time_start && t <= event.time_end)
                })
                .filter_map(|p| hash_of.get(&p.id))
                .collect();
            if within.is_empty() {
                continue;
            }
            n += 1;
            let mut value = json!({
                "@id": format!("tessera:event/{n}"),
                "@type": "Event",
                "kind": event.kind,
                "name": event.title,
                "startDate": iso(event.time_start),
                "endDate": iso(event.time_end),
                "photos": within.iter().map(|h| format!("tessera:photo/{h}")).collect::<Vec<_>>(),
            });
            if let Some(place) = &event.place {
                value["location"] = json!(place);
            }
            let about: Vec<&String> = event
                .member_entities
                .iter()
                .filter_map(|e| ids.get(e))
                .collect();
            if !about.is_empty() {
                value["about"] = json!(about);
            }
            let mut summary = None;
            if let Some(rollup) = store.get_rollup(RollupScope::Event, &event.id.0.to_string())? {
                if view.held_between(event.time_start, event.time_end) {
                    g.summaries_held_back += 1;
                } else {
                    value["description"] = json!(rollup.summary_text);
                    summary = Some(rollup.summary_text);
                }
            }
            g.events.insert(event.time_start.0);
            g.nodes.push(Node {
                value,
                kind: "event",
                name: event.title,
                summary,
            });
        }

        // Months and years, oldest first.
        for (scope, kind) in [(RollupScope::Month, "month"), (RollupScope::Year, "year")] {
            let mut rollups = store.list_rollups(scope)?;
            rollups.sort_by(|a, b| a.scope_id.cmp(&b.scope_id));
            for rollup in rollups {
                let month = kind == "month";
                if !view.photos.iter().any(|p| {
                    p.taken_at
                        .is_some_and(|t| period(t, month) == rollup.scope_id)
                }) {
                    continue;
                }
                if view.held_in_period(&rollup.scope_id) {
                    g.summaries_held_back += 1;
                    continue;
                }
                g.nodes.push(Node {
                    value: json!({
                        "@id": format!("tessera:{kind}/{}", rollup.scope_id),
                        "@type": "Period",
                        "name": rollup.scope_id,
                        "description": rollup.summary_text,
                    }),
                    kind,
                    name: rollup.scope_id,
                    summary: Some(rollup.summary_text),
                });
            }
        }

        // The photos themselves: when, where by name, what is in them.
        for photo in &view.photos {
            let mut value = json!({
                "@id": format!("tessera:photo/{}", hash_of[&photo.id]),
                "@type": "Photograph",
            });
            if let Some(t) = photo.taken_at {
                value["dateCreated"] = json!(iso(t));
            }
            if let Some(place) = place_of(store, photo.id)? {
                value["contentLocation"] = json!(place);
            }
            let tags: Vec<String> = store
                .tags_for(photo.id)?
                .into_iter()
                .map(|t| t.tag)
                .collect();
            if !tags.is_empty() {
                value["keywords"] = json!(tags);
            }
            if let Some(about) = of_photo.get(&photo.id) {
                value["about"] = json!(about);
            }
            // Made, not taken: from what, and whether a model generated it.
            if let Some(made) = store.derivation_of(photo.id)? {
                if let Some(source) = hash_of.get(&made.source_id) {
                    value["isBasedOn"] = json!(format!("tessera:photo/{source}"));
                }
                value["digitalSourceType"] = json!(if made.generated {
                    "http://cv.iptc.org/newscodes/digitalsourcetype/compositeWithTrainedAlgorithmicMedia"
                } else {
                    "http://cv.iptc.org/newscodes/digitalsourcetype/algorithmicMedia"
                });
            }
            g.photos.push(value);
        }
        Ok(g)
    }

    fn document(&self) -> Vec<u8> {
        let graph: Vec<&Value> = self
            .nodes
            .iter()
            .map(|n| &n.value)
            .chain(&self.photos)
            .collect();
        let doc = json!({
            "@context": {
                "@vocab": "https://schema.org/",
                "tessera": "urn:tessera:",
                "photos": { "@type": "@id" },
                "about": { "@type": "@id" },
            },
            "@graph": graph,
        });
        serde_json::to_vec_pretty(&doc).unwrap_or_default()
    }
}

fn type_of(kind: EntityKind) -> &'static str {
    match kind {
        EntityKind::Place => "Place",
        EntityKind::Org => "Organization",
        EntityKind::Vehicle => "Vehicle",
        EntityKind::Pet | EntityKind::Object | EntityKind::Person => "Thing",
    }
}

// ---------------------------------------------------------------------------
// Questions
// ---------------------------------------------------------------------------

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

/// A month key (`"2025-03"`) as it is said: "March 2025".
fn spoken(key: &str) -> String {
    match key.split_once('-') {
        Some((year, month)) => match month.parse::<usize>() {
            Ok(m) if (1..=12).contains(&m) => format!("{} {year}", MONTHS[m - 1]),
            _ => key.to_string(),
        },
        None => key.to_string(),
    }
}

/// Questions the library can answer in its own words: every answer is a
/// summary or a description it already holds, never one made up here.
fn questions(graph: &Graph, captions: &[Captioned<'_>]) -> Vec<Value> {
    let mut out = Vec::new();
    for node in &graph.nodes {
        let Some(answer) = &node.summary else {
            continue;
        };
        let question = match node.kind {
            "event" => format!("Tell me about {}.", node.name),
            "month" | "year" => format!("What do my photos from {} show?", spoken(&node.name)),
            "place" => format!("What do my photos show of {}?", node.name),
            _ => format!("What do my photos show of {}?", node.name),
        };
        out.push(json!({
            "question": question,
            "answer": answer,
            "about": node.value["@id"],
        }));
    }
    for c in captions {
        let (Some(taken), Some(place)) = (c.photo.taken_at, &c.place) else {
            continue;
        };
        let (y, m, d) = taken.civil();
        out.push(json!({
            "question": format!(
                "What is in the photo taken in {place} on {} {d}, {y}?",
                MONTHS[(m as usize).clamp(1, 12) - 1]
            ),
            "answer": c.text,
            "about": format!("tessera:photo/{}", c.photo.content_hash.to_hex()),
        }));
    }
    out
}

// ---------------------------------------------------------------------------
// Corrections
// ---------------------------------------------------------------------------

/// The corrections that are about the world, not about people or about
/// what is held back: a place's name, an event's title. Each is exported
/// only when the thing it is about is — with no graph read, by the photos
/// alone.
fn corrections<S: Source>(store: &S, graph: Option<&Graph>, view: &View) -> Result<Vec<Value>> {
    let read;
    let graph = match graph {
        Some(g) => g,
        None => {
            read = Graph::read(store, view)?;
            &read
        }
    };
    let mut out = Vec::new();
    let mut all = store.list_corrections(1_000_000)?;
    all.reverse(); // oldest first, the order they are folded in
    for c in all {
        let parse = |s: &Option<String>| -> Value {
            s.as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Null)
        };
        let (before, after) = (parse(&c.before_json), parse(&c.after_json));
        let kept = match c.target.split_once(':') {
            Some(("place", name)) => {
                graph.places.contains(name)
                    || after["label"]
                        .as_str()
                        .is_some_and(|l| graph.places.contains(l))
            }
            Some(("event", start)) => start
                .parse::<i64>()
                .is_ok_and(|s| graph.events.contains(&s)),
            _ => false,
        };
        if kept {
            out.push(json!({
                "target": c.target,
                "before": before,
                "after": after,
                "by": c.user,
                "at": format!("{}Z", iso(c.created_at)),
            }));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

fn io(e: std::io::Error) -> Error {
    Error::InvalidData(format!("the export could not be written: {e}"))
}

fn json_err(e: serde_json::Error) -> Error {
    Error::InvalidData(e.to_string())
}

/// A timestamp as `2025-03-22T14:05:09` — no zone: a capture time is the
/// camera's wall clock.
fn iso(t: Timestamp) -> String {
    let (y, m, d) = t.civil();
    let s = t.0.rem_euclid(86_400_000) / 1000;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// A folder only the owner can open.
fn make_private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).map_err(io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(io)?;
    }
    Ok(())
}

/// A file only the owner can read. The library is encrypted where it
/// lies; an export is not, so it is at least nobody else's to open.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(io)?;
    file.write_all(bytes).map_err(io)
}

fn write(dir: &Path, name: &str, records: usize, bytes: &[u8]) -> Result<FileEntry> {
    write_private(&dir.join(name), bytes)?;
    Ok(FileEntry {
        name: name.into(),
        records,
        bytes: bytes.len() as u64,
        blake3: blake3::hash(bytes).to_hex().to_string(),
    })
}

/// Exports in `root`, newest first, by folder name — each one's manifest,
/// or why it could not be read.
pub fn list(root: &Path) -> Vec<(String, std::result::Result<Manifest, String>)> {
    let mut out = BTreeMap::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let manifest = fs::read(entry.path().join(MANIFEST))
            .map_err(|_| "it has no manifest".to_string())
            .and_then(|b| {
                serde_json::from_slice::<Manifest>(&b)
                    .map_err(|_| "its manifest cannot be read".to_string())
            });
        out.insert(name, manifest);
    }
    out.into_iter().rev().collect()
}
