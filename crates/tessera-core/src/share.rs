//! Sharing between hubs (spec §9.2–§9.3): peers, what each is granted, and
//! what each has asked for.
//!
//! **Pairing, not accounts.** A peer is a public key the owner has pinned,
//! by redeeming a one-time invite that travelled out of band — a QR code, a
//! text message. Nothing else identifies anyone: the transport authenticates
//! every connection by that key, so "who is asking" is never a claim the
//! asker makes.
//!
//! **Default deny, enforced at home.** A peer sees exactly what a live
//! [`Share`] grants it and nothing else, and the owner's hub decides that on
//! every request (Design Law 5). A share that was revoked, one that belongs
//! to someone else, and one that never existed all read the same from the
//! other side: there is no such share.
//!
//! These traits are storage only — no transport, no crypto. That lives in
//! `tessera-share`.

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::model::{AlbumId, Photo, PhotoId, Timestamp, VaultId};

/// Row identity of a paired peer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct PeerId(pub i64);

/// Row identity of a share.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct ShareId(pub i64);

/// Row identity of a space.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct SpaceId(pub i64);

/// A hub this one has paired with.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Peer {
    /// Row identity.
    pub id: PeerId,
    /// The peer's public key, hex — what the transport authenticates.
    pub endpoint: String,
    /// What the peer called itself when it paired; the owner may rename it.
    pub name: String,
    /// Where it was last reachable, as the transport serialises it. A hint
    /// for dialing, never an identity.
    pub addr_hint: Option<String>,
    /// The relay it said it leaves things on while it is offline, if any.
    /// Also only a hint: whatever is collected there is sealed and signed by
    /// the peer's own key, so a wrong relay can withhold but never forge.
    #[serde(default)]
    pub relay_hint: Option<String>,
    /// When the pairing happened.
    pub paired_at: Timestamp,
}

/// What a peer may do in a shared collection (spec §9.2).
///
/// In a space the owner's words for these are a *share* (`View`) and a
/// *collaboration* (`Contribute`, `Curate`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Look, within the content and memory levels.
    View,
    /// Look, and add photos of their own.
    Contribute,
    /// Look, add photos, and take any photo out of a space — out of the
    /// space only: nothing a peer does deletes a photo from the owner's
    /// library. Only a space's members are given it.
    Curate,
    /// Everything a contributor can, and manage the collection. Reserved:
    /// nothing a peer can do yet needs more than `Curate`.
    Admin,
}

/// How much of the pixels a peer receives (spec §9.2).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentLevel {
    /// No pixels — a memory-only share, a collaborative journal.
    None,
    /// Previews only.
    Thumbnails,
    /// The original files.
    Full,
}

/// How much of what the library *knows* a peer receives (spec §9.2).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryLevel {
    /// Nothing but that a photo exists and when it was taken.
    None,
    /// Dates and places.
    Facts,
    /// Descriptions too.
    Rich,
}

macro_rules! stored_enum {
    ($ty:ident { $($variant:ident => $s:literal),* $(,)? }) => {
        impl $ty {
            /// The stored spelling.
            pub fn as_str(self) -> &'static str {
                match self { $($ty::$variant => $s),* }
            }

            /// Parse the stored spelling.
            pub fn parse(s: &str) -> Option<Self> {
                match s { $($s => Some($ty::$variant),)* _ => None }
            }
        }
    };
}

stored_enum!(Role { View => "view", Contribute => "contribute", Curate => "curate", Admin => "admin" });
stored_enum!(ContentLevel { None => "none", Thumbnails => "thumbnails", Full => "full" });
stored_enum!(MemoryLevel { None => "none", Facts => "facts", Rich => "rich" });

impl Role {
    /// Whether this role may add photos to the collection.
    pub fn may_contribute(self) -> bool {
        matches!(self, Role::Contribute | Role::Curate | Role::Admin)
    }

    /// Whether this role may take photos out of a space.
    pub fn may_remove(self) -> bool {
        matches!(self, Role::Curate | Role::Admin)
    }
}

/// One kind of photo a share takes in, or leaves out: every condition given
/// must hold (spec §9.2). "Belleville in May 2024" is one selection; "the
/// Job 42 album, and anything tagged *crew*" is two.
///
/// **People** (§9.2's people-clusters) choose photos by who is in them, and
/// so are the one condition read from the face layer — inside the owner's
/// hub, when the scope is evaluated, and nowhere else. What leaves is the
/// photos; no face, box, vector or name goes with them (Design Law 7).
/// The rules are those of tags, for the same reason: what the detector
/// thinks does not widen what leaves.
///
/// - *Taking in* by person takes only photos the owner has **confirmed**
///   show them — unless the selection says `unconfirmed`, the owner's
///   explicit choice to send the library's matches without asking.
/// - *Leaving out* by person leaves out any photo the library matched to
///   them, confirmed or not, **and every photo not yet checked for faces**:
///   a new photo in the album must not leave before the face pass has seen
///   it.
/// - A person is named by a random key, never a cluster number, because
///   cluster numbers are handed out again once faces are turned off.
///   When the key no longer exists the selection fails closed: taking in,
///   it takes nothing; leaving out, it leaves out everything.
#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Selection {
    /// In this album.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<AlbumId>,
    /// In this vault. The only way into one: a photo in a vault is never
    /// taken in by a selection that does not name its vault, and even then
    /// only while the vault is unlocked (see `tessera-share`'s policy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<VaultId>,
    /// Filed under this town, or this area (`Illinois` takes in
    /// `St. Clair County, Illinois`). Case does not matter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
    /// Taken at or after this time, ms. A photo with no capture time is
    /// never inside a date range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_from: Option<i64>,
    /// Taken before this time, ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_to: Option<i64>,
    /// Carrying this tag. To take a photo *in*, only the owner's own tags
    /// count — a detector's guess does not widen what leaves the hub. To
    /// leave one *out*, any tag does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Somewhere under this folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// Showing this person: the person's sharing key (see above), from the
    /// owner's face layer. Never leaves the hub, like the rest of a scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// With `person`, taking in: also photos the library matched to them
    /// that the owner has not confirmed. Off unless the owner chose it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unconfirmed: bool,
    /// Taken out of this space by its owner or a member. Only ever leaves
    /// out, and only a space of someone carries it: there a photo can be in
    /// the space because it shows them, and taking it out of the album
    /// alone would not take it out of the space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken_out_of: Option<SpaceId>,
}

impl Selection {
    /// Everything in one album.
    pub fn album(album: AlbumId) -> Self {
        Selection {
            album: Some(album),
            ..Selection::default()
        }
    }

    /// The same selection, tidied: text trimmed, tags lower-cased, a
    /// folder without its trailing separator. Refuses one that names
    /// nothing, or a range that ends before it starts.
    pub fn normalised(&self) -> std::result::Result<Self, String> {
        let text = |v: &Option<String>| {
            v.as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_string)
        };
        let folder = text(&self.folder).map(|f| {
            let trimmed = f.trim_end_matches(['/', '\\']);
            if trimmed.is_empty() {
                f[..1].to_string()
            } else {
                trimmed.to_string()
            }
        });
        let person = text(&self.person).map(|p| p.to_lowercase());
        let out = Selection {
            album: self.album,
            vault: self.vault,
            place: text(&self.place),
            taken_from: self.taken_from,
            taken_to: self.taken_to,
            tag: text(&self.tag).map(|t| t.to_lowercase()),
            folder,
            // Only means anything beside a person.
            unconfirmed: self.unconfirmed && person.is_some(),
            person,
            taken_out_of: self.taken_out_of,
        };
        if out == Selection::default() {
            return Err("a selection has to name something".into());
        }
        if let (Some(from), Some(to)) = (out.taken_from, out.taken_to) {
            if to <= from {
                return Err("a date range has to end after it starts".into());
            }
        }
        Ok(out)
    }

    /// One line naming exactly what this selects, in a fixed order, so two
    /// selections that choose the same photos read the same.
    fn key(&self) -> String {
        fn esc(v: &str) -> String {
            v.replace('\\', "\\\\")
                .replace(';', "\\;")
                .replace('\n', "\\n")
        }
        let mut parts = Vec::new();
        if let Some(a) = self.album {
            parts.push(format!("album={}", a.0));
        }
        if let Some(v) = self.vault {
            parts.push(format!("vault={}", v.0));
        }
        if let Some(p) = &self.place {
            parts.push(format!("place={}", esc(&p.to_lowercase())));
        }
        if let Some(t) = self.taken_from {
            parts.push(format!("from={t}"));
        }
        if let Some(t) = self.taken_to {
            parts.push(format!("to={t}"));
        }
        if let Some(t) = &self.tag {
            parts.push(format!("tag={}", esc(t)));
        }
        if let Some(f) = &self.folder {
            parts.push(format!("folder={}", esc(f)));
        }
        if let Some(p) = &self.person {
            parts.push(format!("person={}", esc(p)));
            if self.unconfirmed {
                parts.push("unconfirmed".into());
            }
        }
        if let Some(s) = self.taken_out_of {
            parts.push(format!("out={}", s.0));
        }
        parts.join(";")
    }
}

/// What a share holds: every photo any `include` selection takes in, less
/// every photo any `exclude` selection names (spec §9.2) — and, beneath
/// that and never overridden by it, less everything held back from sharing
/// at all (vaulted, sensitive, gone).
#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Scope {
    /// Taken in.
    pub include: Vec<Selection>,
    /// Left out, whatever took it in.
    #[serde(default)]
    pub exclude: Vec<Selection>,
    /// Sensitive photos the owner chose, one by one, to send through this
    /// share anyway (spec §9.1: sensitive is excluded from every grant
    /// unless explicitly added). Each is one the scope takes in; every other
    /// sensitive photo stays held back. Never a vaulted photo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sensitive: Vec<PhotoId>,
}

impl Scope {
    /// One album, nothing left out — what every share was before scopes.
    pub fn album(album: AlbumId) -> Self {
        Scope {
            include: vec![Selection::album(album)],
            exclude: Vec::new(),
            sensitive: Vec::new(),
        }
    }

    /// The same scope, tidied. Refuses one that takes nothing in.
    pub fn normalised(&self) -> std::result::Result<Self, String> {
        let tidy = |v: &[Selection]| {
            v.iter()
                .map(Selection::normalised)
                .collect::<std::result::Result<Vec<_>, String>>()
        };
        let mut sensitive = self.sensitive.clone();
        sensitive.sort_by_key(|p| p.0);
        sensitive.dedup();
        let out = Scope {
            include: tidy(&self.include)?,
            exclude: tidy(&self.exclude)?,
            sensitive,
        };
        if out.include.is_empty() {
            return Err("a share has to take something in".into());
        }
        if out.include.iter().any(|s| s.taken_out_of.is_some()) {
            return Err("what was taken out of a space can only be left out".into());
        }
        Ok(out)
    }

    /// A name for exactly the photos this scope holds: two shares with the
    /// same key hold the same photos, and only then. It is what a relay
    /// collection is filed under, so photos are sealed once per set of
    /// photos — never under keys a peer holds for a smaller set.
    pub fn key(&self) -> String {
        let lines = |sign: char, v: &[Selection]| {
            let mut l: Vec<String> = v.iter().map(|s| format!("{sign}{}", s.key())).collect();
            l.sort();
            l.dedup();
            l
        };
        let mut out = lines('+', &self.include);
        out.extend(lines('-', &self.exclude));
        // Sensitive photos let through are part of what it holds.
        let mut sensitive: Vec<i64> = self.sensitive.iter().map(|p| p.0).collect();
        sensitive.sort_unstable();
        sensitive.dedup();
        out.extend(sensitive.into_iter().map(|p| format!("!{p}")));
        out.join("\n")
    }

    /// The albums it takes photos in from.
    pub fn albums(&self) -> impl Iterator<Item = AlbumId> + '_ {
        self.include.iter().filter_map(|s| s.album)
    }

    /// Whether it leaves out what was taken out of a space — which only a
    /// space's own members' shares do.
    pub fn names_a_space(&self) -> bool {
        self.include
            .iter()
            .chain(&self.exclude)
            .any(|s| s.taken_out_of.is_some())
    }

    /// Every person it names, taking in or leaving out.
    pub fn people(&self) -> impl Iterator<Item = &str> + '_ {
        self.include
            .iter()
            .chain(&self.exclude)
            .filter_map(|s| s.person.as_deref())
    }

    /// The same scope with every person it takes in widened to the
    /// library's unconfirmed matches — what it would hold if the owner
    /// confirmed everything waiting. For the owner's count, never a grant.
    pub fn with_unconfirmed(&self) -> Self {
        let mut out = self.clone();
        for s in &mut out.include {
            if s.person.is_some() {
                s.unconfirmed = true;
            }
        }
        out
    }

    /// The same scope without the people it leaves out — so the owner can
    /// be told how many photos those rules hold back.
    pub fn without_people_left_out(&self) -> Self {
        let mut out = self.clone();
        out.exclude.retain(|s| s.person.is_none());
        out
    }
}

/// The person a scope names, as the owner's hub knows them now.
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct ScopePerson {
    /// Their cluster in the face layer.
    pub cluster_id: i64,
    /// The owner's name for them, when they have one.
    pub name: Option<String>,
}

/// A grant of a scope of photos to one peer.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Share {
    /// Row identity.
    pub id: ShareId,
    /// What the peer sees it called. The owner's words: the scope itself
    /// never leaves the hub, since its exclusions and folders would say
    /// what is being kept back, and where.
    pub name: String,
    /// Which photos.
    pub scope: Scope,
    /// The album a contributing peer's photos are added to, when there is
    /// one. Always one the scope takes in, so what they add is in the share.
    pub landing: Option<AlbumId>,
    /// Who it is shared with.
    pub peer: PeerId,
    /// What they may do.
    pub role: Role,
    /// How much of the pixels they get.
    pub content: ContentLevel,
    /// How much of the library's knowledge they get.
    pub memory: MemoryLevel,
    /// Whether their agents may search it through this hub (spec §8.7).
    /// Off unless the owner turns it on: "family can view my photos, but
    /// their agents can't scrape them".
    pub agents: bool,
    /// The space it makes its peer a member of, when it does.
    #[serde(default)]
    pub space: Option<SpaceId>,
    /// When it was granted.
    pub created_at: Timestamp,
    /// When it was taken back, if it was.
    pub revoked_at: Option<Timestamp>,
}

/// A share to grant.
#[derive(Clone, PartialEq, Debug)]
pub struct NewShare {
    /// What the peer sees it called.
    pub name: String,
    /// Which photos.
    pub scope: Scope,
    /// Where contributions go; required for a contributing role, and must
    /// be an album the scope takes in.
    pub landing: Option<AlbumId>,
    /// Who.
    pub peer: PeerId,
    /// The three dials.
    pub role: Role,
    /// See [`Share::content`].
    pub content: ContentLevel,
    /// See [`Share::memory`].
    pub memory: MemoryLevel,
    /// See [`Share::agents`].
    pub agents: bool,
    /// See [`Share::space`].
    pub space: Option<SpaceId>,
}

/// A joint gallery several peers look at and add to (spec §9.4): one of
/// the owner's albums, and a share of it to each member.
///
/// The photos live here, in the owner's library — what a member adds is
/// imported into the album, like any contribution — so every member sees
/// what every other added, by the owner's rules, and the space is gone for
/// everyone the moment the owner closes it. The dials are the space's, the
/// same for every member; what differs from member to member is the role.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Space {
    /// Row identity.
    pub id: SpaceId,
    /// The album that holds it. Its name is the space's name.
    pub album: AlbumId,
    /// Whom it is of, when it is a space of someone: the person's sharing
    /// key. Its gallery is then the album *and* every photo the owner has
    /// confirmed shows them — a childhood reel, a parent's anniversary —
    /// less what was taken out of it. Never leaves the hub.
    #[serde(default)]
    pub person: Option<String>,
    /// How much of the pixels members get.
    pub content: ContentLevel,
    /// How much of the library's knowledge members get.
    pub memory: MemoryLevel,
    /// Whether members' agents may search it.
    pub agents: bool,
    /// When it was made.
    pub created_at: Timestamp,
    /// When the owner closed it, if they did.
    pub closed_at: Option<Timestamp>,
}

impl Space {
    /// What every member's share holds: the album; and in a space of
    /// someone, also the photos the owner confirmed show them, less what
    /// was taken out of the space.
    pub fn scope(&self) -> Scope {
        let mut scope = Scope::album(self.album);
        if let Some(key) = &self.person {
            scope.include.push(Selection {
                person: Some(key.clone()),
                ..Selection::default()
            });
            scope.exclude.push(Selection {
                taken_out_of: Some(self.id),
                ..Selection::default()
            });
        }
        scope
    }
}

/// A photo this library asked to have taken out of a peer's space while
/// the peer was offline, as this library keeps track of it.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PendingRemoval {
    /// The share, by its id on the peer's hub.
    pub share: i64,
    /// The photo's content hash.
    pub photo: String,
    /// When it was asked.
    pub asked_at: Timestamp,
    /// The peer's refusal, once it said no.
    pub refused: Option<String>,
}

/// One request a peer made, and what became of it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct PeerAuditEntry {
    /// Row id (monotonic).
    pub id: i64,
    /// The peer that asked; `None` when the asker was not a paired peer.
    pub peer: Option<PeerId>,
    /// The asker's public key, hex — recorded even for strangers.
    pub endpoint: String,
    /// What was asked, e.g. `"list"`, `"fetch"`, `"contribute"`.
    pub request: String,
    /// The share it concerned, when it named one.
    pub share: Option<ShareId>,
    /// Whether it was answered.
    pub allowed: bool,
    /// What was returned or refused, briefly — a count, a photo, a reason.
    pub detail: String,
    /// When.
    pub created_at: Timestamp,
}

/// Storage for peers, invites, shares and the per-peer audit log.
pub trait ShareStore {
    /// Remember a one-time pairing secret, by its hash, until `expires_at`.
    fn create_invite(&self, secret_hash: &str, expires_at: Timestamp) -> Result<()>;

    /// Spend an invite: `true` exactly once, and only before it expires.
    fn redeem_invite(&self, secret_hash: &str, now: Timestamp) -> Result<bool>;

    /// Pin a peer's key under a name, or refresh one already pinned. Returns
    /// its id either way.
    fn pin_peer(&self, endpoint: &str, name: &str, addr_hint: Option<&str>) -> Result<PeerId>;

    /// The peer with this key, if it is pinned.
    fn peer_by_endpoint(&self, endpoint: &str) -> Result<Option<Peer>>;

    /// A peer by id.
    fn get_peer(&self, id: PeerId) -> Result<Option<Peer>>;

    /// Every paired peer, by name.
    fn list_peers(&self) -> Result<Vec<Peer>>;

    /// Forget a peer. Every share with it is revoked first, so nothing it was
    /// given outlives the pairing. `false` if there was no such peer.
    fn unpair_peer(&self, id: PeerId) -> Result<bool>;

    /// Grant a share. Checks the peer; the scope is stored as given.
    fn create_share(&self, share: &NewShare) -> Result<ShareId>;

    /// The photos a scope selects, oldest first — before anything is held
    /// back from sharing; that is the policy's to decide, not storage's.
    fn scope_photos(&self, scope: &Scope) -> Result<Vec<Photo>>;

    /// Whether a scope selects one photo.
    fn in_scope(&self, scope: &Scope, photo: PhotoId) -> Result<bool>;

    /// The person a scope's key names, if the face layer still knows them:
    /// which cluster, and the owner's name for it. The one thing the
    /// sharing path reads from the face layer besides which photos match —
    /// for the owner's screen and the default share name, never for a peer.
    fn scope_person(&self, key: &str) -> Result<Option<ScopePerson>>;

    /// A share by id, revoked or not.
    fn get_share(&self, id: ShareId) -> Result<Option<Share>>;

    /// Every share, newest first, revoked ones included.
    fn list_shares(&self) -> Result<Vec<Share>>;

    /// The live shares granted to one peer.
    fn shares_for_peer(&self, peer: PeerId) -> Result<Vec<Share>>;

    /// Take a share back. `false` if it did not exist or was already revoked.
    fn revoke_share(&self, id: ShareId) -> Result<bool>;

    /// Let the peer's agents search a live share, or stop them. `false` if
    /// there is no such live share. Unlike the scope this can change in
    /// place: it decides who on their side may ask, not what is shared.
    fn set_share_agents(&self, id: ShareId, allowed: bool) -> Result<bool>;

    /// Whether a share's originals keep where they were taken. No, unless
    /// the owner said so: an original leaves without its GPS.
    fn keeps_location(&self, id: ShareId) -> Result<bool>;

    /// Let a live share's originals keep where they were taken, or not.
    /// `false` if there is no such live share.
    fn set_keep_location(&self, id: ShareId, keep: bool) -> Result<bool>;

    /// Change what a live share's peer may do. `false` if there is no such
    /// live share. Whether the new role suits the share is the policy's to
    /// check.
    fn set_share_role(&self, id: ShareId, role: Role) -> Result<bool>;

    /// Change what a live share holds and what it is called. `false` if
    /// there is no such live share, or it is a space's — a member's share
    /// follows its space. Whether the scope is one the owner may grant is
    /// the policy's to check (`tessera_share::edit`).
    fn set_share_scope(
        &self,
        id: ShareId,
        name: &str,
        scope: &Scope,
        landing: Option<AlbumId>,
    ) -> Result<bool>;

    /// Make one of the owner's albums into a space — of someone, when
    /// `person` names their key. One space per album.
    fn create_space(
        &self,
        album: AlbumId,
        person: Option<&str>,
        content: ContentLevel,
        memory: MemoryLevel,
        agents: bool,
    ) -> Result<SpaceId>;

    /// Note that a photo was taken out of a space. Putting it into the
    /// space's album again puts it back.
    fn take_out_of_space(&self, space: SpaceId, photo: PhotoId) -> Result<()>;

    /// A space by id, closed or not.
    fn get_space(&self, id: SpaceId) -> Result<Option<Space>>;

    /// The spaces still open, newest first.
    fn list_spaces(&self) -> Result<Vec<Space>>;

    /// Close a space: every member's share is revoked with it. The album
    /// and its photos stay in the library. `false` if it was not open.
    fn close_space(&self, id: SpaceId) -> Result<bool>;

    /// Let a space's members' agents search it, or stop them — the space
    /// and every live member's share together. `false` if it is not open.
    fn set_space_agents(&self, id: SpaceId, allowed: bool) -> Result<bool>;

    /// Whether a space's originals keep where they were taken.
    fn space_keeps_location(&self, id: SpaceId) -> Result<bool>;

    /// Let a space's originals keep where they were taken, or not — the
    /// space and every live member's share together. `false` if it is not
    /// open.
    fn set_space_keep_location(&self, id: SpaceId, keep: bool) -> Result<bool>;

    /// Record that a photo arrived from a peer through a share.
    fn record_contribution(&self, photo: PhotoId, peer: PeerId, share: ShareId) -> Result<()>;

    /// Who contributed a photo, if a peer did.
    fn contributed_by(&self, photo: PhotoId) -> Result<Option<PeerId>>;

    /// Note that a photo was asked out of a peer's space while the peer was
    /// away. Asking again starts it afresh.
    fn add_pending_removal(&self, peer: PeerId, share: i64, photo: &str) -> Result<()>;

    /// What was asked of one of a peer's shares and not yet settled.
    fn pending_removals(&self, peer: PeerId, share: i64) -> Result<Vec<PendingRemoval>>;

    /// Note the peer's refusal of a pending removal.
    fn refuse_pending_removal(
        &self,
        peer: PeerId,
        share: i64,
        photo: &str,
        reason: &str,
    ) -> Result<bool>;

    /// Forget a pending removal: done, or its refusal read.
    fn clear_pending_removal(&self, peer: PeerId, share: i64, photo: &str) -> Result<bool>;

    /// Append to the per-peer audit log.
    fn record_peer_audit(
        &self,
        peer: Option<PeerId>,
        endpoint: &str,
        request: &str,
        share: Option<ShareId>,
        allowed: bool,
        detail: &str,
    ) -> Result<()>;

    /// The most recent audit entries for one peer, newest first.
    fn peer_audit(&self, peer: PeerId, limit: usize) -> Result<Vec<PeerAuditEntry>>;

    /// The most recent audit entries from anyone, strangers included.
    fn recent_peer_audit(&self, limit: usize) -> Result<Vec<PeerAuditEntry>>;
}

/// A set of photos shared through a relay: its queue there, and the key
/// that names its photos without revealing their content hashes to the
/// relay. One per [`Scope::key`], however many shares hold that scope.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RelayCollection {
    /// The scope's key.
    pub collection: String,
    /// The queue's name on the relay — random, so it says nothing either.
    pub queue: String,
    /// Keys the names of photos in the queue.
    pub naming_key: Vec<u8>,
    /// The epoch new photos are sealed under.
    pub epoch: i64,
}

/// One epoch's collection keys. A new epoch begins whenever someone who held
/// the last one should not read what comes next (spec §9.3).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RelayEpoch {
    /// Counts up from 1.
    pub epoch: i64,
    /// Seals previews.
    pub preview_key: Vec<u8>,
    /// Seals originals — a different key, so a previews-only peer holding
    /// the preview key cannot open an original it finds on the relay.
    pub original_key: Vec<u8>,
}

/// A hub that was handed a collection's current keys, and which of them. Kept
/// by key, not by peer row: a peer that is unpaired loses its row's key, and
/// this is how the next publish knows whom to shut out and what to rotate.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RelayHolder {
    /// The hub's public key, hex.
    pub endpoint: String,
    /// Previews, or originals too.
    pub content: ContentLevel,
}

/// A photo already on the relay, in one rendition.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RelayBlob {
    /// Its keyed name in the album's queue.
    pub name: String,
    /// The epoch whose key sealed it.
    pub epoch: i64,
    /// BLAKE3 of what was sealed, hex — carried in the signed manifest, so a
    /// peer can tell the photo it opened is the one the owner meant.
    pub digest: String,
    /// Sealed size in bytes.
    pub size: u64,
}

/// A share's manifest as last left on the relay.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RelayManifest {
    /// The share.
    pub share: ShareId,
    /// The hub it was sealed to.
    pub endpoint: String,
    /// A digest of what it said, so an unchanged one is not sent again.
    pub digest: String,
}

/// What the owner's hub remembers about sharing through a relay: which
/// collections it keeps there, under which keys, who holds them, and what it has
/// already put there. Owner-side only; the relay remembers none of this in
/// a form it can read.
pub trait RelayStore {
    /// The relay this hub uses, as the owner set it.
    fn relay_addr(&self) -> Result<Option<String>>;

    /// Set (or, with `None`, forget) the relay this hub uses.
    fn set_relay_addr(&self, addr: Option<&str>) -> Result<()>;

    /// Remember the relay a peer said it uses.
    fn set_peer_relay(&self, peer: PeerId, relay: Option<&str>) -> Result<()>;

    /// Every collection kept on the relay.
    fn relay_collections(&self) -> Result<Vec<RelayCollection>>;

    /// One collection, if it is kept there.
    fn relay_collection(&self, collection: &str) -> Result<Option<RelayCollection>>;

    /// Begin keeping a collection on the relay, at epoch 1 with these keys.
    fn start_relay_collection(
        &self,
        collection: &str,
        queue: &str,
        naming_key: &[u8],
        preview_key: &[u8],
        original_key: &[u8],
    ) -> Result<RelayCollection>;

    /// Begin a new epoch with new keys. Returns its number. Whoever held the
    /// old keys holds none of the new ones until they are handed out again.
    fn rotate_relay_collection(
        &self,
        collection: &str,
        preview_key: &[u8],
        original_key: &[u8],
    ) -> Result<i64>;

    /// Every epoch's keys for a collection, oldest first.
    fn relay_epochs(&self, collection: &str) -> Result<Vec<RelayEpoch>>;

    /// Who holds a collection's current keys.
    fn relay_holders(&self, collection: &str) -> Result<Vec<RelayHolder>>;

    /// Replace who holds a collection's current keys.
    fn set_relay_holders(&self, collection: &str, holders: &[RelayHolder]) -> Result<()>;

    /// The photos already on the relay for a collection.
    fn relay_blobs(&self, relay: &str, collection: &str) -> Result<Vec<RelayBlob>>;

    /// Record that a photo is on the relay.
    fn record_relay_blob(&self, relay: &str, collection: &str, blob: &RelayBlob) -> Result<()>;

    /// Forget a photo taken off the relay.
    fn forget_relay_blob(&self, relay: &str, collection: &str, name: &str) -> Result<()>;

    /// Forget a collection entirely: its keys, holders and photos.
    fn forget_relay_collection(&self, relay: &str, collection: &str) -> Result<()>;

    /// Every manifest left on the relay.
    fn relay_manifests(&self, relay: &str) -> Result<Vec<RelayManifest>>;

    /// Record a manifest left on the relay.
    fn record_relay_manifest(
        &self,
        relay: &str,
        share: ShareId,
        endpoint: &str,
        digest: &str,
    ) -> Result<()>;

    /// Forget a manifest taken off the relay.
    fn forget_relay_manifest(&self, relay: &str, share: ShareId) -> Result<()>;

    /// The record of what was left on a relay, from before hubs used more
    /// than one, adopted by `relay` — the one it was made for. Once.
    fn adopt_relay_records(&self, relay: &str) -> Result<()>;
}
