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
//! This trait is storage only — no transport, no crypto. That lives in
//! `tessera-share`.

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::model::{AlbumId, PhotoId, Timestamp};

/// Row identity of a paired peer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct PeerId(pub i64);

/// Row identity of a share.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct ShareId(pub i64);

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
    /// When the pairing happened.
    pub paired_at: Timestamp,
}

/// What a peer may do in a shared collection (spec §9.2).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Look, within the content and memory levels.
    View,
    /// Look, and add photos of their own.
    Contribute,
    /// Everything a contributor can, and manage the collection. Reserved:
    /// nothing a peer can do yet needs more than `Contribute`.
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

stored_enum!(Role { View => "view", Contribute => "contribute", Admin => "admin" });
stored_enum!(ContentLevel { None => "none", Thumbnails => "thumbnails", Full => "full" });
stored_enum!(MemoryLevel { None => "none", Facts => "facts", Rich => "rich" });

impl Role {
    /// Whether this role may add photos to the collection.
    pub fn may_contribute(self) -> bool {
        matches!(self, Role::Contribute | Role::Admin)
    }
}

/// A grant of one album to one peer.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Share {
    /// Row identity.
    pub id: ShareId,
    /// The album shared.
    pub album: AlbumId,
    /// Who it is shared with.
    pub peer: PeerId,
    /// What they may do.
    pub role: Role,
    /// How much of the pixels they get.
    pub content: ContentLevel,
    /// How much of the library's knowledge they get.
    pub memory: MemoryLevel,
    /// When it was granted.
    pub created_at: Timestamp,
    /// When it was taken back, if it was.
    pub revoked_at: Option<Timestamp>,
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

    /// Share an album with a peer.
    fn create_share(
        &self,
        album: AlbumId,
        peer: PeerId,
        role: Role,
        content: ContentLevel,
        memory: MemoryLevel,
    ) -> Result<ShareId>;

    /// A share by id, revoked or not.
    fn get_share(&self, id: ShareId) -> Result<Option<Share>>;

    /// Every share, newest first, revoked ones included.
    fn list_shares(&self) -> Result<Vec<Share>>;

    /// The live shares granted to one peer.
    fn shares_for_peer(&self, peer: PeerId) -> Result<Vec<Share>>;

    /// Take a share back. `false` if it did not exist or was already revoked.
    fn revoke_share(&self, id: ShareId) -> Result<bool>;

    /// Record that a photo arrived from a peer through a share.
    fn record_contribution(&self, photo: PhotoId, peer: PeerId, share: ShareId) -> Result<()>;

    /// Who contributed a photo, if a peer did.
    fn contributed_by(&self, photo: PhotoId) -> Result<Option<PeerId>>;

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
