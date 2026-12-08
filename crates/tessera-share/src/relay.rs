//! Sharing while one side is offline: what the owner leaves on a relay, and
//! how a peer collects it (spec §9.3).
//!
//! **The owner decides first, then seals.** Everything left on the relay is
//! what a live request would have been answered with at that moment —
//! [`policy`](crate::policy)'s own filtering, the same dials, the same
//! absences — sealed so the relay can read none of it:
//!
//! - a **manifest** per share, sealed to that peer alone and signed by the
//!   owner: the share's name, its photos, and what this peer may know about
//!   each —
//!   plus the collection keys this peer may hold;
//! - each photo **once** per collection — the photos of one scope, however
//!   many shares hold it — in the collection's queue, sealed under its key
//!   for that rendition and named by a keyed hash, so the relay never sees a
//!   content hash it could look up;
//! - an **inbox** where contributing peers leave photos, and space members
//!   ask for photos to be taken out, each sealed to the owner and signed by
//!   the sender, and decided when the owner is next online.
//!
//! **Keys rotate when someone should stop reading.** Previews and originals
//! have separate keys, so a previews-only peer cannot open an original it
//! finds. When a peer loses a share, or drops from originals to previews,
//! the collection starts a new epoch with new keys, handed only to whoever is
//! still entitled; the relay is also told to stop serving them. What they
//! already collected stays with them — that is cryptographic reality, and
//! the documentation says so.
//!
//! **The peer trusts the owner's signature, not the relay.** A manifest that
//! does not open under the pinned owner key is ignored; a photo whose digest
//! is not the one the signed manifest names is refused. A relay can withhold
//! things, and can be slow; it cannot invent or swap them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use iroh::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use tessera_core::{
    ContentLevel, Peer, RelayBlob, RelayCollection, RelayHolder, Share, ShareId, Timestamp,
};
use tessera_relay::{Access, Mailbox, RelayError};

use crate::hub::{RemotePhoto, RemoteShare};
use crate::policy::{self, Places, ShareLibrary};
use crate::seal::{open_from, seal_to, CollectionKey};
use crate::wire::Size;
use crate::ShareError;

/// What a manifest is sealed for.
const MANIFEST: &[u8] = b"tessera/relay/manifest/1";

/// What a contribution is sealed for.
const CONTRIBUTION: &[u8] = b"tessera/relay/contribution/1";

/// What a request to take a photo out of a space is sealed for.
const REMOVAL: &[u8] = b"tessera/relay/removal/1";

/// How a removal's name in the inbox starts; contributions start with
/// their share's id, so never with this.
const REMOVAL_PREFIX: &str = "rm-";

/// The owner's queue that contributing peers may drop photos into.
pub const INBOX: &str = "inbox";

/// The queue of manifests for one peer.
fn to_queue(endpoint: &str) -> String {
    format!("to-{endpoint}")
}

fn manifest_key(share: ShareId) -> String {
    format!("share-{}", share.0)
}

/// Associated data for one photo in one queue: a sealed preview cannot be
/// passed off as another photo, another rendition or another collection's.
fn blob_aad(queue: &str, name: &str) -> Vec<u8> {
    format!("tessera/relay/blob/1|{queue}|{name}").into_bytes()
}

/// A photo's name on the relay: keyed by a secret only the owner holds, so
/// the relay cannot test a content hash it knows against the queue.
///
/// An original that keeps where it was taken (`located`) is named apart
/// from one without: when that choice changes, the other goes up and the
/// first comes down. ("full" was the name of every original before
/// locations were removed, so those are replaced too.)
fn blob_name(
    naming_key: &[u8],
    size: Size,
    located: bool,
    hash: &str,
) -> Result<String, ShareError> {
    let key: [u8; 32] = naming_key
        .try_into()
        .map_err(|_| ShareError::Invalid("a naming key is 32 bytes".into()))?;
    let tier = match (size, located) {
        (Size::Thumb, _) => "thumb",
        (Size::Full, true) => "full",
        (Size::Full, false) => "original",
    };
    let mut hasher = blake3::Hasher::new_keyed(&key);
    hasher.update(tier.as_bytes());
    hasher.update(b":");
    hasher.update(hash.as_bytes());
    Ok(hasher.finalize().to_hex()[..32].to_string())
}

fn hex(bytes: &[u8]) -> String {
    crate::invite::hex(bytes)
}

fn unhex(text: &str) -> Result<Vec<u8>, ShareError> {
    crate::invite::unhex(text).ok_or_else(|| ShareError::Invalid("not hex".into()))
}

fn random32() -> Result<[u8; 32], ShareError> {
    Ok(CollectionKey::generate()?.to_bytes())
}

/// A photo as it sits on the relay: where, under which epoch's key, and what
/// it must hash to once opened.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct BlobRef {
    /// Its name in the collection's queue.
    pub name: String,
    /// Which epoch's key sealed it.
    pub epoch: i64,
    /// BLAKE3 of the opened bytes, hex.
    pub digest: String,
}

/// One epoch's keys, as much of them as a peer may hold.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct EpochKeys {
    /// The epoch.
    pub epoch: i64,
    /// Opens previews, hex.
    pub preview: Option<String>,
    /// Opens originals, hex — only for a peer whose share carries them.
    pub original: Option<String>,
}

/// A photo in a manifest.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ManifestPhoto {
    /// What the share says about it.
    #[serde(flatten)]
    pub photo: RemotePhoto,
    /// Its preview, when the share carries previews.
    #[serde(default)]
    pub thumb: Option<BlobRef>,
    /// Its original, when the share carries originals.
    #[serde(default)]
    pub full: Option<BlobRef>,
}

/// Everything one share holds, as left for its peer.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Manifest {
    /// The share, as the peer sees it.
    pub share: RemoteShare,
    /// The collection's queue on the relay, when the share carries pictures.
    pub queue: Option<String>,
    /// The keys this peer may hold, oldest epoch first.
    pub keys: Vec<EpochKeys>,
    /// The photos.
    pub photos: Vec<ManifestPhoto>,
    /// When the owner sealed it, ms. A peer never goes back to an older one,
    /// so a relay cannot roll a share back to what it used to hold.
    pub published_at: i64,
}

impl Manifest {
    fn key(&self, epoch: i64, size: Size) -> Result<CollectionKey, ShareError> {
        let keys = self
            .keys
            .iter()
            .find(|k| k.epoch == epoch)
            .ok_or_else(|| ShareError::Refused("this share does not carry that".into()))?;
        let key = match size {
            Size::Thumb => keys.preview.as_deref(),
            Size::Full => keys.original.as_deref(),
        }
        .ok_or_else(|| ShareError::Refused("this share does not carry that".into()))?;
        CollectionKey::from_slice(&unhex(key)?)
    }
}

/// What a publish did.
#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PublishReport {
    /// Collections kept on the relay — one per distinct scope shared.
    pub collections: usize,
    /// Collections that started a new epoch because someone lost access.
    pub rotated: usize,
    /// Photos put on the relay.
    pub uploaded: usize,
    /// Their sealed size.
    pub uploaded_bytes: u64,
    /// Photos taken off it.
    pub removed: usize,
    /// Manifests sealed and left (unchanged ones are not sent again).
    pub manifests: usize,
    /// Manifests taken back, for shares that ended.
    pub withdrawn: usize,
    /// What was taken from the inbox and done: contributions imported, and
    /// photos taken out of spaces.
    pub contributions: usize,
    /// The hub's other relays that could not be reached this time, and why:
    /// they are brought up to date when next reached.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreachable: Vec<String>,
}

/// What a sync collected.
#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct SyncReport {
    /// Shares this peer currently has for us.
    pub shares: usize,
    /// Previews collected.
    pub previews: usize,
    /// Shares that were withdrawn and are gone from here too.
    pub removed: usize,
    /// Originals collected for shares kept here to look through offline.
    #[serde(default)]
    pub originals: usize,
}

/// What a share kept offline holds here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// Whether its originals are collected ahead, not only when opened.
    pub keep: bool,
    /// Originals here now.
    pub originals: usize,
    /// Their size, bytes.
    pub bytes: u64,
    /// Originals the share carries that are not here yet.
    pub missing: usize,
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ShareError> + Send + 'static,
) -> Result<T, ShareError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ShareError::Invalid(e.to_string()))?
}

fn live(peer: &Peer) -> bool {
    !peer.endpoint.starts_with("unpaired:")
}

/// One collection's part of a publish, as decided against the store.
struct CollectionPlan {
    collection: RelayCollection,
    /// Current-epoch key for each rendition.
    preview: CollectionKey,
    original: CollectionKey,
    /// Who may read the collection's queue.
    readers: Vec<String>,
    /// Who held keys before and should be shut out now.
    shut_out: Vec<String>,
    rotated: bool,
    /// Whether its originals keep where they were taken.
    located: bool,
    /// Photos to put there: name, rendition, file, content hash.
    uploads: Vec<(String, Size, PathBuf, String)>,
    /// Names to take off.
    stale: Vec<String>,
}

/// Decide one collection's state on the relay — the photos of one scope,
/// however many shares hold it: its keys (rotating when a holder is losing
/// access), who may read it, and which photos must go up or come down.
/// Store only; no network.
fn plan_collection<S: ShareLibrary>(
    store: &S,
    relay: &str,
    key: &str,
    shares: &[(Share, Peer)],
    located: bool,
) -> Result<CollectionPlan, ShareError> {
    // Who should hold keys, at the most generous of their shares.
    let mut wanted: BTreeMap<String, ContentLevel> = BTreeMap::new();
    for (share, peer) in shares {
        if share.content >= ContentLevel::Thumbnails {
            let level = wanted.entry(peer.endpoint.clone()).or_insert(share.content);
            *level = (*level).max(share.content);
        }
    }
    let collection = match store.relay_collection(key)? {
        Some(c) => c,
        None => {
            let queue = format!("c-{}", &hex(&random32()?)[..24]);
            store.start_relay_collection(key, &queue, &random32()?, &random32()?, &random32()?)?
        }
    };
    let before = store.relay_holders(key)?;
    let losing = |h: &RelayHolder| match wanted.get(&h.endpoint) {
        None => true,
        Some(level) => h.content == ContentLevel::Full && *level < ContentLevel::Full,
    };
    let shut_out: Vec<String> = before
        .iter()
        .filter(|h| !wanted.contains_key(&h.endpoint))
        .map(|h| h.endpoint.clone())
        .collect();
    let rotated = before.iter().any(losing);
    let collection = if rotated {
        let epoch = store.rotate_relay_collection(key, &random32()?, &random32()?)?;
        RelayCollection {
            epoch,
            ..collection
        }
    } else {
        collection
    };
    let holders: Vec<RelayHolder> = wanted
        .iter()
        .map(|(endpoint, content)| RelayHolder {
            endpoint: endpoint.clone(),
            content: *content,
        })
        .collect();
    store.set_relay_holders(key, &holders)?;
    let epochs = store.relay_epochs(key)?;
    let current = epochs
        .iter()
        .find(|e| e.epoch == collection.epoch)
        .ok_or_else(|| ShareError::Invalid("a collection's current keys are missing".into()))?;
    let preview = CollectionKey::from_slice(&current.preview_key)?;
    let original = CollectionKey::from_slice(&current.original_key)?;

    // Which renditions go up at all: previews if anyone may see them,
    // originals only if someone may have them.
    let any = !wanted.is_empty();
    let full = wanted.values().any(|c| *c == ContentLevel::Full);
    let mut needed: HashMap<String, (Size, PathBuf, String)> = HashMap::new();
    if any {
        // A scope's shareable photos are the same for every share holding
        // it; only what is said about them differs. That is why a
        // collection is one scope and never one album: a peer given part of
        // an album must not hold the keys to the rest of it.
        for photo in policy::contents(store, &shares[0].0, policy::Reach::Relay)? {
            let hash = photo.content_hash.to_hex();
            let path = PathBuf::from(&photo.file_path);
            let name = blob_name(&collection.naming_key, Size::Thumb, located, &hash)?;
            needed.insert(name, (Size::Thumb, path.clone(), hash.clone()));
            if full {
                let name = blob_name(&collection.naming_key, Size::Full, located, &hash)?;
                needed.insert(name, (Size::Full, path, hash));
            }
        }
    }
    let have: HashSet<String> = store
        .relay_blobs(relay, key)?
        .into_iter()
        .map(|b| b.name)
        .collect();
    let uploads = needed
        .iter()
        .filter(|(name, _)| !have.contains(*name))
        .map(|(name, (size, path, hash))| (name.clone(), *size, path.clone(), hash.clone()))
        .collect();
    let stale = have
        .iter()
        .filter(|name| !needed.contains_key(*name))
        .cloned()
        .collect();
    Ok(CollectionPlan {
        collection,
        preview,
        original,
        readers: wanted.into_keys().collect(),
        shut_out,
        rotated,
        located,
        uploads,
        stale,
    })
}

/// The collection a share's photos go up in: one per scope, so every
/// share of the same photos shares their keys — and apart for originals
/// that keep where they were taken, since a peer holding a collection's
/// keys can read all of it.
fn collection_key<S: ShareLibrary>(store: &S, share: &Share) -> Result<(String, bool), ShareError> {
    let key = share.scope.key();
    let located = share.content >= ContentLevel::Full && store.keeps_location(share.id)?;
    Ok(if located {
        (format!("{key} with location"), true)
    } else {
        (key, false)
    })
}

/// Seal one share's manifest for its peer. Returns the sealed bytes and a
/// digest of what it says (without the time), or `None` when that digest is
/// what was last left.
fn seal_manifest<S: ShareLibrary>(
    store: &S,
    relay: &str,
    key: &SecretKey,
    share: &Share,
    peer: &Peer,
    collection: Option<&RelayCollection>,
) -> Result<Option<(Vec<u8>, String)>, ShareError> {
    let blobs: HashMap<String, RelayBlob> = match collection {
        Some(c) => store
            .relay_blobs(relay, &c.collection)?
            .into_iter()
            .map(|b| (b.name.clone(), b))
            .collect(),
        None => HashMap::new(),
    };
    let located = collection_key(store, share)?.1;
    let refer = |size: Size, hash: &str| -> Result<Option<BlobRef>, ShareError> {
        let Some(c) = collection else { return Ok(None) };
        let allowed = match size {
            Size::Thumb => share.content >= ContentLevel::Thumbnails,
            Size::Full => share.content >= ContentLevel::Full,
        };
        if !allowed {
            return Ok(None);
        }
        Ok(blobs
            .get(&blob_name(&c.naming_key, size, located, hash)?)
            .map(|b| BlobRef {
                name: b.name.clone(),
                epoch: b.epoch,
                digest: b.digest.clone(),
            }))
    };
    let mut photos = Vec::new();
    for (_, entry) in policy::entries(store, share, policy::Reach::Relay)? {
        let photo: RemotePhoto =
            serde_json::from_value(entry).map_err(|e| ShareError::Invalid(e.to_string()))?;
        let thumb = refer(Size::Thumb, &photo.photo)?;
        let full = refer(Size::Full, &photo.photo)?;
        photos.push(ManifestPhoto { photo, thumb, full });
    }
    let keys = match collection {
        Some(c) if share.content >= ContentLevel::Thumbnails => store
            .relay_epochs(&c.collection)?
            .into_iter()
            .map(|e| EpochKeys {
                epoch: e.epoch,
                preview: Some(hex(&e.preview_key)),
                original: (share.content >= ContentLevel::Full).then(|| hex(&e.original_key)),
            })
            .collect(),
        _ => Vec::new(),
    };
    let mut described: RemoteShare = serde_json::from_value(policy::describe(store, share)?)
        .map_err(|e| ShareError::Invalid(e.to_string()))?;
    described.photos = photos.len();
    let mut manifest = Manifest {
        share: described,
        queue: (share.content >= ContentLevel::Thumbnails)
            .then(|| collection.map(|c| c.queue.clone()))
            .flatten(),
        keys,
        photos,
        published_at: 0,
    };
    let digest = blake3::hash(
        &serde_json::to_vec(&manifest).map_err(|e| ShareError::Invalid(e.to_string()))?,
    )
    .to_hex()
    .to_string();
    let last = store
        .relay_manifests(relay)?
        .into_iter()
        .find(|m| m.share == share.id);
    if last.is_some_and(|m| m.digest == digest && m.endpoint == peer.endpoint) {
        return Ok(None);
    }
    manifest.published_at = Timestamp::now().0;
    let body = serde_json::to_vec(&manifest).map_err(|e| ShareError::Invalid(e.to_string()))?;
    let them: PublicKey = peer
        .endpoint
        .parse()
        .map_err(|_| ShareError::Invalid(format!("peer {} has no key", peer.name)))?;
    Ok(Some((seal_to(key, &them, MANIFEST, &body)?, digest)))
}

/// Leave everything the owner currently shares on the relay, take down what
/// it no longer shares, and collect what contributors left in the inbox.
///
/// Idempotent and incremental: photos already there are not sent again, and
/// an unchanged manifest is not resealed. Safe to run on a timer.
pub async fn publish<S: ShareLibrary + Send + Sync + 'static>(
    store: Arc<S>,
    places: Places,
    key: SecretKey,
    mailbox: &Mailbox,
) -> Result<PublishReport, ShareError> {
    // What this relay holds is recorded under its key: a hub may leave its
    // shares on more than one.
    let relay = mailbox.relay_id();
    // --- First what contributors left, so their photos go up with the rest
    //     of the share in this same publish.
    let mut report = PublishReport {
        contributions: drain_inbox(store.clone(), places.clone(), key.clone(), mailbox).await?,
        ..PublishReport::default()
    };

    // --- What is shared, by scope, with whom.
    let s = store.clone();
    let live: Vec<(Share, Peer, (String, bool))> = blocking(move || {
        let mut out = Vec::new();
        for share in s.list_shares()? {
            if share.revoked_at.is_some() {
                continue;
            }
            if let Some(peer) = s.get_peer(share.peer)?.filter(live) {
                let key = collection_key(s.as_ref(), &share)?;
                out.push((share, peer, key));
            }
        }
        Ok(out)
    })
    .await?;
    let mut by_scope: BTreeMap<String, (bool, Vec<(Share, Peer)>)> = BTreeMap::new();
    for (share, peer, (key, located)) in &live {
        by_scope
            .entry(key.clone())
            .or_insert_with(|| (*located, Vec::new()))
            .1
            .push((share.clone(), peer.clone()));
    }
    let live_shares: Vec<(Share, Peer, String)> = live
        .into_iter()
        .map(|(share, peer, (key, _))| (share, peer, key))
        .collect();

    // --- Each collection: keys, readers, photos.
    let mut collections: HashMap<String, RelayCollection> = HashMap::new();
    for (key, (located, shares)) in &by_scope {
        let (s, k, shares_for_plan, r, located) = (
            store.clone(),
            key.clone(),
            shares.clone(),
            relay.clone(),
            *located,
        );
        let plan = blocking(move || plan_collection(s.as_ref(), &r, &k, &shares_for_plan, located))
            .await?;
        let queue = plan.collection.queue.clone();
        for endpoint in &plan.shut_out {
            mailbox.deny(&queue, endpoint).await?;
        }
        for endpoint in &plan.readers {
            mailbox.allow(&queue, endpoint, Access::Read).await?;
        }
        for (name, size, path, hash) in &plan.uploads {
            let (p, path, hash, size) = (places.clone(), path.clone(), hash.clone(), *size);
            let located = plan.located;
            let bytes = blocking(move || match size {
                Size::Thumb => p
                    .thumbs
                    .jpeg_from_file(&tessera_core::ContentHash::from_hex(&hash)?, &path)
                    .map_err(Into::into),
                // Without where it was taken, unless the owner keeps it; one
                // whose location cannot be removed is not offered.
                Size::Full => {
                    policy::original_to_send(&path, located)?.map_err(ShareError::Refused)
                }
            })
            .await;
            // A file that went missing since it was indexed is skipped, not
            // fatal: the manifest simply will not offer it.
            let Ok(bytes) = bytes else { continue };
            let digest = blake3::hash(&bytes).to_hex().to_string();
            let sealing = match size {
                Size::Thumb => &plan.preview,
                Size::Full => &plan.original,
            };
            let sealed = sealing.seal(&blob_aad(&queue, name), &bytes)?;
            mailbox.put(&mailbox.me(), &queue, name, &sealed).await?;
            let blob = RelayBlob {
                name: name.clone(),
                epoch: plan.collection.epoch,
                digest,
                size: sealed.len() as u64,
            };
            report.uploaded += 1;
            report.uploaded_bytes += blob.size;
            let (s, k) = (store.clone(), key.clone());
            let r = relay.clone();
            blocking(move || Ok(s.record_relay_blob(&r, &k, &blob)?)).await?;
        }
        for name in &plan.stale {
            mailbox.delete(&queue, name).await?;
            let (s, k, name) = (store.clone(), key.clone(), name.clone());
            let r = relay.clone();
            blocking(move || Ok(s.forget_relay_blob(&r, &k, &name)?)).await?;
            report.removed += 1;
        }
        report.collections += 1;
        report.rotated += usize::from(plan.rotated);
        collections.insert(key.clone(), plan.collection);
    }

    // --- A manifest per live share, sealed to its peer.
    let me = mailbox.me();
    for (share, peer, collection_key) in &live_shares {
        let (s, k, sh, pe) = (store.clone(), key.clone(), share.clone(), peer.clone());
        let collection = collections.get(collection_key).cloned();
        let sealed = {
            let r = relay.clone();
            blocking(move || seal_manifest(s.as_ref(), &r, &k, &sh, &pe, collection.as_ref()))
                .await?
        };
        let queue = to_queue(&peer.endpoint);
        mailbox.allow(&queue, &peer.endpoint, Access::Read).await?;
        if share.role.may_contribute() {
            mailbox.allow(INBOX, &peer.endpoint, Access::Write).await?;
        }
        let Some((bytes, digest)) = sealed else {
            continue;
        };
        mailbox
            .put(&me, &queue, &manifest_key(share.id), &bytes)
            .await?;
        let (s, sh, pe, r) = (store.clone(), share.clone(), peer.clone(), relay.clone());
        blocking(move || {
            s.record_relay_manifest(&r, sh.id, &pe.endpoint, &digest)?;
            // Left, not asked for: the audit says what went where all the same.
            let what = match sh.content {
                ContentLevel::None => "no pictures",
                ContentLevel::Thumbnails => "previews",
                ContentLevel::Full => "originals",
            };
            s.record_peer_audit(
                Some(pe.id),
                &pe.endpoint,
                "relay",
                Some(sh.id),
                true,
                &format!("left a manifest on the relay ({what})"),
            )?;
            Ok(())
        })
        .await?;
        report.manifests += 1;
    }

    // --- Take back what is no longer shared.
    let (s, r) = (store.clone(), relay.clone());
    let (published, gone_collections) = blocking(move || {
        let gone: Vec<RelayCollection> = s
            .relay_collections()?
            .into_iter()
            .filter(|c| !by_scope.contains_key(&c.collection))
            .collect();
        Ok((s.relay_manifests(&r)?, gone))
    })
    .await?;
    let live_ids: HashSet<ShareId> = live_shares.iter().map(|(s, _, _)| s.id).collect();
    let still_shared: HashSet<&str> = live_shares
        .iter()
        .map(|(_, p, _)| p.endpoint.as_str())
        .collect();
    let contributing: HashSet<&str> = live_shares
        .iter()
        .filter(|(s, _, _)| s.role.may_contribute())
        .map(|(_, p, _)| p.endpoint.as_str())
        .collect();
    for m in published.iter().filter(|m| !live_ids.contains(&m.share)) {
        let queue = to_queue(&m.endpoint);
        if still_shared.contains(m.endpoint.as_str()) {
            mailbox.delete(&queue, &manifest_key(m.share)).await?;
        } else {
            // Nothing left for this hub at all: its queue goes, and so does
            // its say in ours.
            mailbox.drop_queue(&queue).await?;
        }
        if !contributing.contains(m.endpoint.as_str()) {
            mailbox.deny(INBOX, &m.endpoint).await?;
        }
        let (s, id) = (store.clone(), m.share);
        let r = relay.clone();
        blocking(move || Ok(s.forget_relay_manifest(&r, id)?)).await?;
        report.withdrawn += 1;
    }
    for c in gone_collections {
        mailbox.drop_queue(&c.queue).await?;
        let s = store.clone();
        let r = relay.clone();
        blocking(move || Ok(s.forget_relay_collection(&r, &c.collection)?)).await?;
    }

    Ok(report)
}

/// The header inside a sealed contribution.
#[derive(Serialize, Deserialize)]
struct ContributionHeader {
    share: i64,
    filename: String,
}

/// Seal a photo for `owner`'s inbox: a header and the file, signed by us.
fn seal_contribution(
    key: &SecretKey,
    owner: &PublicKey,
    share: i64,
    filename: &str,
    bytes: &[u8],
) -> Result<Vec<u8>, ShareError> {
    let header = serde_json::to_vec(&ContributionHeader {
        share,
        filename: filename.to_string(),
    })
    .map_err(|e| ShareError::Invalid(e.to_string()))?;
    let mut body = Vec::with_capacity(4 + header.len() + bytes.len());
    body.extend_from_slice(&(header.len() as u32).to_be_bytes());
    body.extend_from_slice(&header);
    body.extend_from_slice(bytes);
    seal_to(key, owner, CONTRIBUTION, &body)
}

fn open_contribution(
    key: &SecretKey,
    sender: &PublicKey,
    data: &[u8],
) -> Result<(ContributionHeader, Vec<u8>), ShareError> {
    let body = open_from(key, sender, CONTRIBUTION, data)?;
    let bad = || ShareError::Invalid("a malformed contribution".into());
    let len = u32::from_be_bytes(
        body.get(..4)
            .ok_or_else(bad)?
            .try_into()
            .map_err(|_| bad())?,
    ) as usize;
    let header = body.get(4..4 + len).ok_or_else(bad)?;
    let header: ContributionHeader = serde_json::from_slice(header).map_err(|_| bad())?;
    Ok((header, body[4 + len..].to_vec()))
}

/// A request to take a photo out of a space, as left in the inbox.
#[derive(Serialize, Deserialize)]
struct RemovalRequest {
    share: i64,
    photo: String,
}

/// Import what contributors left in the inbox, and take out what members
/// asked to have taken out, each decided by the same rules as a live
/// request, and audited — in the order they were left. Returns how many
/// were done.
async fn drain_inbox<S: ShareLibrary + Send + Sync + 'static>(
    store: Arc<S>,
    places: Places,
    key: SecretKey,
    mailbox: &Mailbox,
) -> Result<usize, ShareError> {
    let me = mailbox.me();
    let items = match mailbox.list(&me, INBOX, 0).await {
        Ok(items) => items,
        Err(RelayError::Refused(_)) => return Ok(0),
        Err(e) => return Err(e.into()),
    };
    let mut taken = 0;
    for item in items {
        // The relay files each under the key that left it; that is a claim
        // to check against the signature inside, not a fact.
        let (sender, name) = item
            .key
            .strip_prefix("from/")
            .and_then(|rest| rest.split_once('/'))
            .unwrap_or_default();
        let (sender, removal) = (sender.to_string(), name.starts_with(REMOVAL_PREFIX));
        let data = mailbox.get(&me, INBOX, &item.key).await?;
        let (s, p, k) = (store.clone(), places.clone(), key.clone());
        let accepted = blocking(move || {
            let peer = s.peer_by_endpoint(&sender)?;
            let sender_key = sender
                .parse::<PublicKey>()
                .map_err(|_| ShareError::Invalid("no sender".into()));
            if removal {
                return take_out(s.as_ref(), peer, &sender, sender_key, &k, &data);
            }
            let opened = sender_key.and_then(|pk| open_contribution(&k, &pk, &data));
            let (peer, (header, bytes)) = match (peer, opened) {
                (Some(peer), Ok(opened)) => (peer, opened),
                (peer, _) => {
                    s.record_peer_audit(
                        peer.map(|p| p.id),
                        &sender,
                        "contribute",
                        None,
                        false,
                        "left on the relay, and not from who it claimed",
                    )?;
                    return Ok(false);
                }
            };
            let reply = match policy::usable(s.as_ref(), &peer, header.share)? {
                Some(share) => {
                    policy::contribute(s.as_ref(), &p, &peer, &share, &header.filename, bytes)?
                }
                None => policy::Reply {
                    header: serde_json::Value::Null,
                    body: Vec::new(),
                    detail: policy::NO_SUCH_SHARE.into(),
                    allowed: false,
                },
            };
            s.record_peer_audit(
                Some(peer.id),
                &peer.endpoint,
                "contribute",
                Some(ShareId(header.share)),
                reply.allowed,
                &format!("via the relay: {}", reply.detail),
            )?;
            Ok(reply.allowed)
        })
        .await?;
        mailbox.delete(INBOX, &item.key).await?;
        taken += usize::from(accepted);
    }
    Ok(taken)
}

/// Decide one removal left in the inbox, as a live one would be decided.
fn take_out<S: ShareLibrary>(
    store: &S,
    peer: Option<Peer>,
    sender: &str,
    sender_key: Result<PublicKey, ShareError>,
    key: &SecretKey,
    data: &[u8],
) -> Result<bool, ShareError> {
    let opened = sender_key
        .and_then(|pk| open_from(key, &pk, REMOVAL, data))
        .and_then(|body| {
            serde_json::from_slice::<RemovalRequest>(&body)
                .map_err(|_| ShareError::Invalid("a malformed removal".into()))
        });
    let (peer, request) = match (peer, opened) {
        (Some(peer), Ok(request)) => (peer, request),
        (peer, _) => {
            store.record_peer_audit(
                peer.map(|p| p.id),
                sender,
                "remove",
                None,
                false,
                "left on the relay, and not from who it claimed",
            )?;
            return Ok(false);
        }
    };
    let (allowed, detail) = match policy::usable(store, &peer, request.share)? {
        Some(share) => {
            let reply = policy::remove(store, &share, &request.photo)?;
            (reply.allowed, reply.detail)
        }
        None => (false, policy::NO_SUCH_SHARE.to_string()),
    };
    store.record_peer_audit(
        Some(peer.id),
        &peer.endpoint,
        "remove",
        Some(ShareId(request.share)),
        allowed,
        &format!("via the relay: {detail}"),
    )?;
    Ok(allowed)
}

/// Leave a request in `owner`'s inbox to take a photo out of a space, for
/// it to decide when it is next online.
pub async fn queue_removal(
    key: &SecretKey,
    mailbox: &Mailbox,
    owner: &Peer,
    share: i64,
    photo: &str,
) -> Result<(), ShareError> {
    let them: PublicKey = owner
        .endpoint
        .parse()
        .map_err(|_| ShareError::Invalid(format!("peer {} has no key", owner.name)))?;
    if !photo.chars().all(|c| c.is_ascii_hexdigit()) || photo.len() < 32 {
        return Err(ShareError::Invalid("that is not a photo's hash".into()));
    }
    let body = serde_json::to_vec(&RemovalRequest {
        share,
        photo: photo.to_string(),
    })
    .map_err(|e| ShareError::Invalid(e.to_string()))?;
    let sealed = seal_to(key, &them, REMOVAL, &body)?;
    // Named by what it asks, so asking twice leaves one.
    let name = format!("{REMOVAL_PREFIX}{share}-{}", &photo[..32]);
    mailbox.put(&owner.endpoint, INBOX, &name, &sealed).await?;
    Ok(())
}

/// Leave a photo in `owner`'s inbox for it to import when it is next online.
pub async fn queue_contribution(
    key: &SecretKey,
    mailbox: &Mailbox,
    owner: &Peer,
    share: i64,
    filename: &str,
    bytes: &[u8],
) -> Result<String, ShareError> {
    let them: PublicKey = owner
        .endpoint
        .parse()
        .map_err(|_| ShareError::Invalid(format!("peer {} has no key", owner.name)))?;
    let hash = blake3::hash(bytes).to_hex().to_string();
    let sealed = seal_contribution(key, &them, share, filename, bytes)?;
    // Named by what it is, so sending the same photo twice leaves one.
    let name = format!("{share}-{}", &hash[..32]);
    mailbox.put(&owner.endpoint, INBOX, &name, &sealed).await?;
    Ok(hash)
}

/// What a peer shares with us, as collected from its relay: one folder per
/// peer, holding each share's opened manifest and the photos collected so
/// far, each already checked against the owner's signature.
#[derive(Clone, Debug)]
pub struct Mirror {
    root: PathBuf,
}

impl Mirror {
    /// The mirror under `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Mirror { root: root.into() }
    }

    fn dir(&self, peer: &Peer) -> PathBuf {
        self.root.join(&peer.endpoint)
    }

    fn manifest_path(&self, peer: &Peer, share: i64) -> PathBuf {
        self.dir(peer).join(format!("share-{share}.json"))
    }

    fn blob_path(&self, peer: &Peer, name: &str) -> PathBuf {
        self.dir(peer).join("blobs").join(name)
    }

    /// Every share collected from this peer, by id.
    pub fn manifests(&self, peer: &Peer) -> Result<Vec<Manifest>, ShareError> {
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(self.dir(peer)) else {
            return Ok(out);
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("share-") && name.ends_with(".json") {
                let bytes = tessera_core::sealed::read(&entry.path())?;
                if let Ok(m) = serde_json::from_slice::<Manifest>(&bytes) {
                    out.push(m);
                }
            }
        }
        out.sort_by_key(|m| m.share.id);
        Ok(out)
    }

    /// One share collected from this peer.
    pub fn manifest(&self, peer: &Peer, share: i64) -> Result<Option<Manifest>, ShareError> {
        match tessera_core::sealed::read(&self.manifest_path(peer, share)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn offline_path(&self, peer: &Peer, share: i64) -> PathBuf {
        self.dir(peer).join(format!("offline-{share}"))
    }

    /// Whether this share's originals are kept here ahead (spec §9.2,
    /// "cached or stream-only"): collected at every sync, not only when one
    /// is opened — so the share can be looked through in full with its
    /// owner away and the relay out of reach.
    pub fn keeps_originals(&self, peer: &Peer, share: i64) -> bool {
        self.offline_path(peer, share).exists()
    }

    /// Keep this share's originals here ahead, or stop. Stopping takes away
    /// the originals only it named; previews stay, as for every share.
    pub fn keep_originals(&self, peer: &Peer, share: i64, keep: bool) -> Result<(), ShareError> {
        let path = self.offline_path(peer, share);
        if keep {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&path, b"")?;
            return Ok(());
        }
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let Some(manifest) = self.manifest(peer, share)? else {
            return Ok(());
        };
        // What another share kept here names stays.
        let others: HashSet<String> = self
            .manifests(peer)?
            .into_iter()
            .filter(|m| m.share.id != share && self.keeps_originals(peer, m.share.id))
            .flat_map(|m| m.photos.into_iter().filter_map(|p| p.full.map(|b| b.name)))
            .collect();
        for blob in manifest.photos.iter().filter_map(|p| p.full.as_ref()) {
            if !others.contains(&blob.name) {
                let _ = std::fs::remove_file(self.blob_path(peer, &blob.name));
            }
        }
        Ok(())
    }

    /// What this share keeps here: whether its originals are kept ahead,
    /// and how many are here.
    pub fn kept(&self, peer: &Peer, share: i64) -> Result<Kept, ShareError> {
        let mut kept = Kept {
            keep: self.keeps_originals(peer, share),
            ..Kept::default()
        };
        if let Some(manifest) = self.manifest(peer, share)? {
            for blob in manifest.photos.iter().filter_map(|p| p.full.as_ref()) {
                match std::fs::metadata(self.blob_path(peer, &blob.name)) {
                    Ok(meta) => {
                        kept.originals += 1;
                        kept.bytes += meta.len();
                    }
                    Err(_) => kept.missing += 1,
                }
            }
        }
        Ok(kept)
    }

    /// When this peer's shares were last collected, ms — `None` if never.
    pub fn synced_at(&self, peer: &Peer) -> Option<i64> {
        let text = std::fs::read_to_string(self.dir(peer).join("synced-at")).ok()?;
        text.trim().parse().ok()
    }

    /// Forget everything collected from a peer.
    pub fn forget(&self, peer: &Peer) -> Result<(), ShareError> {
        match std::fs::remove_dir_all(self.dir(peer)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// A photo's bytes, if already collected and still what the manifest
    /// says it is.
    fn cached(&self, peer: &Peer, blob: &BlobRef) -> Option<Vec<u8>> {
        let bytes = tessera_core::sealed::read(&self.blob_path(peer, &blob.name)).ok()?;
        (blake3::hash(&bytes).to_hex().as_str() == blob.digest).then_some(bytes)
    }

    fn keep(&self, peer: &Peer, name: &str, bytes: &[u8]) -> Result<(), ShareError> {
        // Whole or not at all, and sealed in an encrypted library.
        tessera_core::sealed::write(&self.blob_path(peer, name), bytes)?;
        Ok(())
    }
}

/// Fetch and open one photo from the relay, checking it is the one the
/// signed manifest names.
async fn collect(
    mailbox: &Mailbox,
    owner: &Peer,
    manifest: &Manifest,
    blob: &BlobRef,
    size: Size,
) -> Result<Vec<u8>, ShareError> {
    let queue = manifest
        .queue
        .as_deref()
        .ok_or_else(|| ShareError::Refused("this share carries no pictures".into()))?;
    let sealed = mailbox.get(&owner.endpoint, queue, &blob.name).await?;
    let bytes = manifest
        .key(blob.epoch, size)?
        .open(&blob_aad(queue, &blob.name), &sealed)?;
    if blake3::hash(&bytes).to_hex().as_str() != blob.digest {
        return Err(ShareError::Invalid(
            "the relay returned a photo the owner did not send".into(),
        ));
    }
    Ok(bytes)
}

/// Collect what `owner` left for us on its relay: every share's manifest,
/// and every preview not yet here. Shares that were withdrawn are removed
/// from the mirror too — revocation is the owner's call, and a share that
/// ended is not left looking live on this side.
pub async fn sync(
    key: &SecretKey,
    mailbox: &Mailbox,
    mirror: &Mirror,
    owner: &Peer,
) -> Result<SyncReport, ShareError> {
    let mut report = SyncReport::default();
    let owner_key: PublicKey = owner
        .endpoint
        .parse()
        .map_err(|_| ShareError::Invalid(format!("peer {} has no key", owner.name)))?;
    let me = key.public().to_string();
    let items = match mailbox.list(&owner.endpoint, &to_queue(&me), 0).await {
        Ok(items) => items,
        // No queue for us is the owner saying there is nothing for us.
        Err(RelayError::Refused(_)) => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    let mut current: HashSet<i64> = HashSet::new();
    for item in &items {
        let Some(id) = item
            .key
            .strip_prefix("share-")
            .and_then(|n| n.parse::<i64>().ok())
        else {
            continue;
        };
        let sealed = mailbox
            .get(&owner.endpoint, &to_queue(&me), &item.key)
            .await?;
        // Not from the owner, or not for us, or not for this share: ignored,
        // and whatever we had for it stands.
        let Ok(body) = open_from(key, &owner_key, MANIFEST, &sealed) else {
            current.insert(id);
            continue;
        };
        let Ok(manifest) = serde_json::from_slice::<Manifest>(&body) else {
            current.insert(id);
            continue;
        };
        if manifest.share.id != id {
            current.insert(id);
            continue;
        }
        current.insert(id);
        let older = mirror
            .manifest(owner, id)?
            .is_some_and(|m| m.published_at > manifest.published_at);
        if older {
            continue;
        }
        tessera_core::sealed::write(&mirror.manifest_path(owner, id), &body)?;
    }

    // Withdrawn shares go, and so do photos no remaining share names.
    let manifests = mirror.manifests(owner)?;
    for m in manifests.iter().filter(|m| !current.contains(&m.share.id)) {
        std::fs::remove_file(mirror.manifest_path(owner, m.share.id))?;
        let _ = std::fs::remove_file(mirror.offline_path(owner, m.share.id));
        report.removed += 1;
    }
    let manifests: Vec<Manifest> = manifests
        .into_iter()
        .filter(|m| current.contains(&m.share.id))
        .collect();
    let named: HashSet<&str> = manifests
        .iter()
        .flat_map(|m| m.photos.iter())
        .flat_map(|p| [p.thumb.as_ref(), p.full.as_ref()])
        .flatten()
        .map(|b| b.name.as_str())
        .collect();
    if let Ok(entries) = std::fs::read_dir(mirror.dir(owner).join("blobs")) {
        for entry in entries.flatten() {
            if !named.contains(entry.file_name().to_string_lossy().as_ref()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    // Previews, so the share can be looked through while the owner is away.
    // Originals are collected when asked for.
    for manifest in &manifests {
        for photo in &manifest.photos {
            let Some(blob) = &photo.thumb else { continue };
            if mirror.cached(owner, blob).is_some() {
                continue;
            }
            match collect(mailbox, owner, manifest, blob, Size::Thumb).await {
                Ok(bytes) => {
                    mirror.keep(owner, &blob.name, &bytes)?;
                    report.previews += 1;
                }
                // One missing or bad photo does not stop the rest.
                Err(ShareError::Refused(_) | ShareError::Invalid(_)) => {}
                Err(e) => return Err(e),
            }
        }
    }
    // Originals, for the shares kept here to look through offline.
    for manifest in manifests
        .iter()
        .filter(|m| mirror.keeps_originals(owner, m.share.id))
    {
        for photo in &manifest.photos {
            let Some(blob) = &photo.full else { continue };
            if mirror.cached(owner, blob).is_some() {
                continue;
            }
            match collect(mailbox, owner, manifest, blob, Size::Full).await {
                Ok(bytes) => {
                    mirror.keep(owner, &blob.name, &bytes)?;
                    report.originals += 1;
                }
                Err(ShareError::Refused(_) | ShareError::Invalid(_)) => {}
                Err(e) => return Err(e),
            }
        }
    }
    report.shares = manifests.len();
    let dir = mirror.dir(owner);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("synced-at"), Timestamp::now().0.to_string())?;
    Ok(report)
}

/// One photo from a mirrored share: from the mirror when it is there, else
/// from the relay (kept for next time).
pub async fn mirrored_photo(
    mailbox: Option<&Mailbox>,
    mirror: &Mirror,
    owner: &Peer,
    share: i64,
    photo: &str,
    size: Size,
) -> Result<Vec<u8>, ShareError> {
    let manifest = mirror
        .manifest(owner, share)?
        .ok_or_else(|| ShareError::Refused(policy::NO_SUCH_SHARE.into()))?;
    let entry = manifest
        .photos
        .iter()
        .find(|p| p.photo.photo == photo)
        .ok_or_else(|| ShareError::Refused("no such photo".into()))?;
    let blob = match size {
        Size::Thumb => entry.thumb.as_ref(),
        Size::Full => entry.full.as_ref(),
    }
    .ok_or_else(|| {
        ShareError::Refused(match manifest.share.content {
            ContentLevel::None => "this share carries no pictures".into(),
            ContentLevel::Thumbnails if size == Size::Full => {
                "this share carries previews only".into()
            }
            _ => "that photo is not on the relay yet".into(),
        })
    })?;
    if let Some(bytes) = mirror.cached(owner, blob) {
        return Ok(bytes);
    }
    let mailbox = mailbox.ok_or_else(|| {
        ShareError::Transport(format!("{} is offline and has no relay", owner.name))
    })?;
    let bytes = collect(mailbox, owner, &manifest, blob, size).await?;
    mirror.keep(owner, &blob.name, &bytes)?;
    Ok(bytes)
}
