//! Face storage — detections, embeddings, anonymous clusters, and labels
//! (spec §6 Pass 2, §7.1 `face` / `person`, Design Law 7).
//!
//! Faces are **on by default**, until the owner turns them off
//! (`docs/faces.md`). Everything here is local-only by design: face and
//! person rows are never synced, exported, or federated.
//! Clusters are anonymous (`cluster_id`) until the user labels them; a label
//! is one row (`person`) and propagates to every face in the cluster.
//!
//! Like the other AI-fact traits, this one is AI-free: detection and
//! embedding happen in `tessera-ai`; this layer stores plain vectors and does
//! the bookkeeping.

use serde::Serialize;

use crate::error::Result;
use crate::model::PhotoId;

/// Face row identity.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
pub struct FaceId(pub i64);

/// A detected face in a photo (embedding stored, not carried in reads).
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Face {
    /// The face's id.
    pub id: FaceId,
    /// The photo it was found in.
    pub photo_id: PhotoId,
    /// Face bounds as JSON `[x, y, w, h]` in pixels.
    pub bbox: String,
    /// The anonymous cluster this face belongs to, once clustered.
    pub cluster_id: Option<i64>,
    /// The owner has said this face is its cluster's person. Only confirmed
    /// faces take a photo into a share by person, unless the owner chose
    /// otherwise for that share.
    pub confirmed: bool,
    /// Found by an earlier detector, and not (yet) by this one: kept for
    /// what the owner made of it — whose it is, whether they confirmed it —
    /// with no template. Faces are detected again when the detector or the
    /// decoder changes; until the new one reaches this photo, every face
    /// the owner had shaped is like this, and if it never finds this one,
    /// it stays so for the owner to judge.
    pub earlier: bool,
}

/// A face to store, produced by the detector.
#[derive(Clone, PartialEq, Debug)]
pub struct NewFace {
    /// Face bounds as JSON `[x, y, w, h]` in pixels.
    pub bbox: String,
    /// The face embedding (identity vector).
    pub embedding: Vec<f32>,
}

/// A face + embedding + assignment, as the clustering pass reads them.
#[derive(Clone, PartialEq, Debug)]
pub struct FaceEmbedding {
    /// The face's id.
    pub id: FaceId,
    /// The identity vector.
    pub embedding: Vec<f32>,
    /// Current cluster assignment, if any.
    pub cluster_id: Option<i64>,
}

/// One anonymous (or labeled) person cluster, as listed to the owner.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct FaceCluster {
    /// The cluster's id.
    pub cluster_id: i64,
    /// The user-given label, once named.
    pub display_name: Option<String>,
    /// Faces in the cluster.
    pub faces: u64,
    /// Distinct (non-vaulted) photos the cluster appears in.
    pub photos: u64,
}

/// A person the owner has named, as the share form offers them.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct NamedPerson {
    /// The key a share's scope names them by — stable while their faces
    /// are, unlike the cluster number.
    pub key: String,
    /// Their cluster.
    pub cluster_id: i64,
    /// The owner's name for them.
    pub name: String,
    /// Photos showing them.
    pub photos: u64,
    /// Of those, photos where the owner confirmed it is them.
    pub confirmed: u64,
}

/// Whose a paired hub is, as the owner said (spec §9.3, "a pairing anchors
/// naturally to a contact"). Face-layer data: the owner's own screen only.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct PeerAnchor {
    /// The paired hub.
    pub peer: crate::PeerId,
    /// The person it is, while they are still named; `None` when the owner
    /// said it is none of the people in their photos.
    pub person: Option<AnchoredPerson>,
}

/// The person a hub is anchored to.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct AnchoredPerson {
    /// Their key — stable through merges.
    pub key: String,
    /// Their cluster now.
    pub cluster_id: i64,
    /// The owner's name for them.
    pub name: String,
}

/// What merging one person into another moved — kept so it can be undone.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, serde::Deserialize)]
pub struct Merged {
    /// The faces that moved.
    pub faces: Vec<i64>,
    /// The sharing keys that moved with them.
    pub keys: Vec<String>,
}

/// Faces kept from an earlier detector, with no template (see
/// [`Face::earlier`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize)]
pub struct EarlierFaces {
    /// In photos the current detector has not looked at yet.
    pub waiting: u64,
    /// In photos it has looked at, where it did not find them.
    pub not_found: u64,
}

/// The owner's agreement to let what the face layer knows leave this
/// computer — photos chosen by who is in them, sent to someone they share
/// with, and what an agent granted the face tools is told about people —
/// with the wording they agreed to, and when.
///
/// Faces on this computer need no agreement: they are on unless the owner
/// turns them off (see [`faces_on`]). Only putting them to use beyond it
/// waits for one (see [`may_share_people`]). Once given it stands — a
/// restart or a later edit to the wording does not ask again — until faces
/// are turned off, which deletes it with everything else.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct FaceConsent {
    /// The version of the agreement text agreed to — kept as a record of
    /// what was read, never compared to ask again.
    pub version: String,
    /// When.
    pub at: crate::model::Timestamp,
}

/// What faces do on this computer, exactly as the owner reads it on the
/// Faces screen. Lives in `docs/faces.md`.
pub const FACES_NOTICE: &str = include_str!("../../../docs/faces.md");

/// The agreement to share people, exactly as the owner reads it before
/// anything about people leaves this computer. Lives in
/// `docs/faces-consent.md`, so its wording can be read and changed without
/// touching code.
pub const CONSENT_TEXT: &str = include_str!("../../../docs/faces-consent.md");

/// The version of [`CONSENT_TEXT`]: the first 16 hex digits of its BLAKE3
/// hash. Recorded with an agreement, so it says which wording was read.
pub fn consent_version() -> String {
    blake3::hash(CONSENT_TEXT.as_bytes()).to_hex()[..16].to_string()
}

/// Where the library's owner lives, as asked once: the law that decides
/// whether faces may start by themselves.
pub mod region {
    /// Illinois: BIPA, with no exception for personal photos.
    pub const ILLINOIS: &str = "us-il";
    /// Every answer the owner can give.
    pub const ALL: &[&str] = &["us-il", "us-tx", "us-wa", "us", "eu", "ca-qc", "other"];

    /// Whether faces there wait for the owner to take on getting the
    /// consent of the people in their photos.
    pub fn needs_responsibility(region: &str) -> bool {
        region == ILLINOIS
    }
}

/// What still stands between faces and running here, if anything: the
/// owner has not said where they live (`"region"`), or lives where the law
/// needs each person's consent and has not taken that on (`"illinois"`).
pub fn faces_wait_for<S: FaceStore + ?Sized>(store: &S) -> Result<Option<&'static str>> {
    match store.owner_region()? {
        None => Ok(Some("region")),
        Some(r) if region::needs_responsibility(&r) && store.faces_responsibility()?.is_none() => {
            Ok(Some("illinois"))
        }
        Some(_) => Ok(None),
    }
}

/// Whether faces are on in this library: unless the owner turned them off,
/// or lives where faces wait for them to take on the consent of the people
/// in their photos and they have not. Everything faces do on this computer
/// — naming people, suggestions on the owner's screen, saying whose a hub
/// is — needs nothing more. (Finding new faces also waits to know where the
/// owner lives; see [`faces_wait_for`].)
pub fn faces_on<S: FaceStore + ?Sized>(store: &S) -> Result<bool> {
    if store.faces_turned_off()?.is_some() {
        return Ok(false);
    }
    Ok(faces_wait_for(store)? != Some("illinois"))
}

/// The owner's statement, where the law needs each person's consent, that
/// getting it is theirs to do — with the wording they confirmed, and when.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct FacesResponsibility {
    pub version: String,
    pub at: crate::model::Timestamp,
}

/// What the owner confirms in Illinois before faces start (see
/// `docs/faces-illinois.md`).
pub const RESPONSIBILITY_TEXT: &str = include_str!("../../../docs/faces-illinois.md");

/// The version of [`RESPONSIBILITY_TEXT`].
pub fn responsibility_version() -> String {
    blake3::hash(RESPONSIBILITY_TEXT.as_bytes()).to_hex()[..16].to_string()
}

/// The written policy on keeping and destroying face data, as published
/// (`docs/biometric-policy.md`).
pub const BIOMETRIC_POLICY: &str = include_str!("../../../docs/biometric-policy.md");

/// How long templates of people the owner never named are kept, in years,
/// unless the owner chooses otherwise.
pub const DEFAULT_RETENTION_YEARS: u32 = 3;

/// One entry in the record of face data destroyed: when, why, how much.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct FaceDestruction {
    pub at: crate::model::Timestamp,
    /// `"schedule"`, `"person"` or `"faces_off"`.
    pub reason: String,
    pub templates: u64,
    pub people: u64,
}

/// What forgetting one person destroyed.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize)]
pub struct PersonForgotten {
    pub templates: u64,
    pub anchors: u64,
}

/// Whether what the face layer knows may be put to use beyond this
/// computer: a new share or space chosen by who is in the photos, or an
/// agent told about people. Only while faces are on and the owner has
/// agreed to [`CONSENT_TEXT`]. Shares already made, and leaving someone
/// out — which only ever holds photos back — need nothing more.
pub fn may_share_people<S: FaceStore + ?Sized>(store: &S) -> Result<bool> {
    Ok(faces_on(store)? && store.face_consent()?.is_some())
}

/// What withdrawing consent destroyed.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize)]
pub struct FacesForgotten {
    /// Face records — boxes and identity vectors.
    pub faces: u64,
    /// Names given to people.
    pub names: u64,
    /// The database was rewritten afterwards, so nothing deleted is left in
    /// its free space or its write-ahead log. When something else held the
    /// database open and this could not finish, it is finished the next
    /// time the library opens.
    pub scrubbed: bool,
}

/// The circles (spec §10.3): who is photographed, and who with whom, year by
/// year. Built only from the owner's own face layer and only ever shown to
/// the owner — it is never shared, synced, or offered to an agent.
#[derive(Clone, PartialEq, Debug, Default, Serialize)]
pub struct Circles {
    /// People, most-photographed first.
    pub people: Vec<CirclePerson>,
    /// Pairs seen in the same photo, most shared photos first.
    pub ties: Vec<CircleTie>,
}

/// One person in the circles.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct CirclePerson {
    /// The cluster's id.
    pub cluster_id: i64,
    /// The user-given label, once named.
    pub display_name: Option<String>,
    /// Distinct photos they are in, dated or not.
    pub photos: u64,
    /// Dated photos per capture year, oldest year first.
    pub years: Vec<YearCount>,
}

/// Two people seen in the same photos.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct CircleTie {
    /// The lower cluster id.
    pub a: i64,
    /// The higher cluster id.
    pub b: i64,
    /// Distinct photos with both of them, dated or not.
    pub photos: u64,
    /// Dated shared photos per capture year, oldest year first.
    pub years: Vec<YearCount>,
}

/// A count of photos in one capture year.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct YearCount {
    /// The capture year (UTC).
    pub year: i32,
    /// Photos that year.
    pub photos: u64,
}

/// Storage for faces, clusters, and person labels. Scans are versioned per
/// photo (like OCR): an empty scan still completes, and bumping the pass
/// version re-runs detection with no re-ingest.
///
/// **Vaulted photos are excluded from this layer entirely** — clusters are a
/// cross-photo structure, and a vaulted photo surfacing through a person's
/// photo list would leak what the vault hides (Design Law 6).
pub trait FaceStore {
    /// Record a completed scan of `photo` at `pass_version` with no frame
    /// size; see [`FaceStore::put_faces_in`].
    fn put_faces(&self, photo: PhotoId, pass_version: i64, faces: &[NewFace]) -> Result<()> {
        self.put_faces_in(photo, pass_version, None, faces)
    }

    /// Record a completed scan of `photo` at `pass_version`, made of the
    /// image as decoded at `frame` (width, height) pixels — the space the
    /// boxes are in — replacing what an earlier scan of it found.
    ///
    /// **What the owner made of the earlier faces is carried**, onto the new
    /// face at the same place in the frame: a face of someone named (or
    /// once named, so a share may still name them), a confirmed face, a
    /// face the owner took out of someone. Such a face keeps its id — so
    /// its corrections still undo — its cluster and its confirmation, and
    /// takes the new box and template. One the new scan does not find stays
    /// as an [`Face::earlier`] face, without a template. Every other earlier
    /// face goes, and what is new returns unclustered.
    fn put_faces_in(
        &self,
        photo: PhotoId,
        pass_version: i64,
        frame: Option<(u32, u32)>,
        faces: &[NewFace],
    ) -> Result<()>;

    /// The stored faces for a photo.
    fn faces_for(&self, photo: PhotoId) -> Result<Vec<Face>>;

    /// Active, non-vaulted photos never scanned (or scanned before
    /// `pass_version`), up to `limit`.
    fn photos_needing_faces(&self, pass_version: i64, limit: usize) -> Result<Vec<PhotoId>>;

    /// How many photos that is — without building the list.
    fn count_photos_needing_faces(&self, pass_version: i64) -> Result<u64>;

    /// Every stored face with a template, its embedding and assignment
    /// (clustering input). [`Face::earlier`] faces have none, and are not
    /// in it.
    fn all_face_embeddings(&self) -> Result<Vec<FaceEmbedding>>;

    /// The highest cluster number in use or held: by a face, by a name, or
    /// by a sharing key. A new cluster is numbered above it, so it never
    /// takes the number of someone whose faces are, for now, not there.
    fn max_cluster_id(&self) -> Result<i64>;

    /// Assign a face to a cluster.
    fn assign_cluster(&self, face: FaceId, cluster: i64) -> Result<()>;

    /// All clusters with counts, largest first; labeled ones carry their name.
    fn list_people(&self) -> Result<Vec<FaceCluster>>;

    /// A cluster's distinct non-vaulted photos, newest capture first.
    fn person_photos(&self, cluster: i64) -> Result<Vec<PhotoId>>;

    /// The circles: the `limit` most-photographed people that appear in at
    /// least `min_photos` photos, and every tie among them. Active photos
    /// outside the vault only, like the rest of this layer.
    fn circles(&self, limit: usize, min_photos: u64) -> Result<Circles>;

    /// Photos with both people in them, newest capture first.
    fn photos_together(&self, a: i64, b: i64) -> Result<Vec<PhotoId>>;

    /// Label a cluster (one-tap naming; upserts the `person` row). A named
    /// cluster gets a sharing key the first time, which it keeps for as
    /// long as its faces exist — through renames and un-naming alike.
    fn name_person(&self, cluster: i64, name: &str) -> Result<()>;

    /// The other cluster already carrying `name` (case and surrounding
    /// space ignored), if one does.
    fn person_named(&self, name: &str, except: i64) -> Result<Option<i64>>;

    /// Fold `from` into `into`: its faces, and its sharing keys — so a share
    /// that named either names both — move over, and its name goes. The
    /// owner said they are one person; what moved is returned for undo.
    fn merge_people(&self, from: i64, into: i64) -> Result<Merged>;

    /// Undo a merge: the faces and keys that moved go back to `to`, where
    /// they are still in the cluster they were merged into.
    fn unmerge_people(&self, merged: &Merged, from_cluster: i64, to: i64) -> Result<()>;

    /// A cluster's faces in photos the owner can see — unconfirmed first,
    /// then by photo — for checking them one by one.
    fn person_faces(&self, cluster: i64) -> Result<Vec<Face>>;

    /// One face.
    fn get_face(&self, face: FaceId) -> Result<Option<Face>>;

    /// Mark faces of `cluster` confirmed: the given ones, or every
    /// unconfirmed one when `faces` is `None`. Returns those that changed.
    fn confirm_faces(&self, cluster: i64, faces: Option<&[FaceId]>) -> Result<Vec<FaceId>>;

    /// Take confirmation back from these faces.
    fn unconfirm_faces(&self, faces: &[FaceId]) -> Result<()>;

    /// Move one face to `to` — or to a new cluster of its own when `None`,
    /// which is what "not them" means — with `confirmed` as given. Returns
    /// the cluster it is now in.
    fn move_face(&self, face: FaceId, to: Option<i64>, confirmed: bool) -> Result<i64>;

    /// Everyone the owner has named, with their sharing key, most
    /// photographed first.
    fn named_people(&self) -> Result<Vec<NamedPerson>>;

    /// Make a cluster anonymous again. A no-op for one that has no name.
    ///
    /// Undo needs it: the first name a cluster is given has nothing before it
    /// to go back to, and without this the label outlived the correction that
    /// put it there.
    fn unname_person(&self, cluster: i64) -> Result<()>;

    /// Say whose a paired hub is: the person with this key, or — `None` —
    /// none of the people in the photos. Refused for a key nobody named.
    fn anchor_peer(&self, peer: crate::PeerId, person_key: Option<&str>) -> Result<()>;

    /// Forget whose a paired hub is, so it can be asked again.
    fn unanchor_peer(&self, peer: crate::PeerId) -> Result<()>;

    /// Every hub the owner said is someone's, or no one's. An anchor to a
    /// person no longer named is left out: it names no one now.
    fn peer_anchors(&self) -> Result<Vec<PeerAnchor>>;

    /// Total stored faces.
    fn face_count(&self) -> Result<u64>;

    /// Faces kept from an earlier detector: how many wait for the detector
    /// at `pass_version` to reach their photo, and how many it did not find.
    fn earlier_faces(&self, pass_version: i64) -> Result<EarlierFaces>;

    /// The owner's agreement to share people, if they have given it.
    fn face_consent(&self) -> Result<Option<FaceConsent>>;

    /// Record the agreement to share people, to wording `version`.
    fn record_face_consent(&self, version: &str) -> Result<FaceConsent>;

    /// When the owner turned faces off, if they did and have not turned
    /// them on again. Faces are on otherwise.
    fn faces_turned_off(&self) -> Result<Option<crate::model::Timestamp>>;

    /// Turn faces back on after the owner turned them off.
    fn turn_faces_on(&self) -> Result<()>;

    /// Where the owner said they live, once they have (see [`region`]).
    fn owner_region(&self) -> Result<Option<String>>;

    /// Record where the owner lives.
    fn set_owner_region(&self, region: &str) -> Result<()>;

    /// The owner's statement that the consent of the people in their photos
    /// is theirs to get, where the law needs it.
    fn faces_responsibility(&self) -> Result<Option<FacesResponsibility>>;

    /// Record that statement, to wording `version`.
    fn record_faces_responsibility(&self, version: &str) -> Result<FacesResponsibility>;

    /// How many years templates of people never named are kept.
    fn retention_years(&self) -> Result<u32>;

    /// Set it: 1 or 3.
    fn set_retention_years(&self, years: u32) -> Result<()>;

    /// Destroy the faces of people the owner never named, last found
    /// before `before`: their templates and positions go, the photos stay
    /// scanned so they are not found again, and the record says how many.
    fn expire_unnamed_faces(&self, before: crate::model::Timestamp) -> Result<u64>;

    /// Forget one person completely — their faces and templates, their
    /// name, their key, which hubs are theirs, the corrections that named
    /// them, and what agents asked about them — and record it.
    fn forget_person(&self, cluster_id: i64) -> Result<PersonForgotten>;

    /// The record of face data destroyed, newest first.
    fn face_destructions(&self, limit: usize) -> Result<Vec<FaceDestruction>>;

    /// Turn faces off and destroy everything the face pass made: every face
    /// and identity vector, every scan marker, every name given to a person
    /// and the corrections that gave them, the agreement to share people,
    /// and the record of which detector ran — and remember that faces are
    /// off, so nothing is scanned until the owner turns them on again.
    /// Photos are untouched. One transaction — it happens entirely or not
    /// at all.
    fn forget_faces(&self) -> Result<FacesForgotten>;
}
