//! The owner's side of every request: who is asking, what they were given,
//! and what that lets them have (spec §9.2, Design Law 5).
//!
//! Synchronous and transport-free on purpose. Every rule here is decided
//! against the store, so each can be tested without a network, and the
//! transport cannot answer a question this module did not.
//!
//! The rules, in the order they are applied:
//!
//! 1. **Who.** The asker is the key the transport authenticated, never a name
//!    it gave. A key nobody paired with may redeem an invite and nothing else.
//! 2. **Which share.** A share is usable only by the peer it was granted to,
//!    and only until it is revoked. Revoked, someone else's, and never
//!    existed all get the same answer — *no such share* — so a peer learns
//!    nothing about what else this hub holds.
//! 3. **Which photos.** An album's photos, less everything the owner has put
//!    beyond sharing: anything in a vault, anything tiered sensitive, and
//!    anything no longer in the library. They are not refused; they are not
//!    there — not listed, not counted, not fetchable by hash (spec §9.5).
//! 4. **How much of each.** The content dial decides which pixels, the
//!    memory dial which facts. Face and person data is never sent at any
//!    level (Design Law 7): nothing here reads the face layer at all.
//! 5. **What they may add.** Only a contributing role may send a photo in,
//!    and it lands in the shared album, marked with who sent it.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tessera_core::{
    AlbumStore, CaptionStore, ContentHash, ContentLevel, DecodeStore, JobStore, MemoryLevel, Peer,
    Photo, PhotoId, PhotoStatus, PhotoStore, RelayStore, Result as CoreResult, SensitivityTier,
    Share, ShareId, ShareStore, Timestamp,
};
use tessera_index::thumbnail::ThumbnailCache;

use crate::invite::{secret_hash, unhex};
use crate::wire::{Request, Size};

/// Everything the owner's hub needs to answer a peer.
pub trait ShareLibrary:
    PhotoStore + AlbumStore + CaptionStore + ShareStore + RelayStore + JobStore + DecodeStore
{
}

impl<T> ShareLibrary for T where
    T: PhotoStore + AlbumStore + CaptionStore + ShareStore + RelayStore + JobStore + DecodeStore
{
}

/// Where the answering hub keeps what it needs besides the store.
#[derive(Clone, Debug)]
pub struct Places {
    /// The preview cache, for thumbnail fetches.
    pub thumbs: ThumbnailCache,
    /// Where photos contributed by peers are written, one folder per peer.
    pub received: PathBuf,
    /// Where what peers share with us is kept, as collected from their
    /// relay, so it can be looked through while they are offline.
    pub mirror: PathBuf,
}

/// What the hub says back: a JSON header, and bytes when there are some.
#[derive(Debug)]
pub struct Reply {
    /// The header.
    pub header: Value,
    /// A photo, when one was asked for.
    pub body: Vec<u8>,
    /// A short account of what was returned or refused, for the audit log.
    pub detail: String,
    /// Whether the request was answered rather than refused.
    pub allowed: bool,
}

impl Reply {
    fn ok(header: Value, detail: impl Into<String>) -> Self {
        let mut header = header;
        header["ok"] = json!(true);
        Reply {
            header,
            body: Vec::new(),
            detail: detail.into(),
            allowed: true,
        }
    }

    fn refused(message: &str) -> Self {
        Reply {
            header: json!({ "ok": false, "error": message }),
            body: Vec::new(),
            detail: message.to_string(),
            allowed: false,
        }
    }
}

/// The one refusal for every share a peer may not use. Deliberately the
/// same words whether the share was revoked, belongs to someone else, or
/// never existed.
pub const NO_SUCH_SHARE: &str = "no such share";

/// The refusal for a key nobody paired with.
pub const NOT_PAIRED: &str = "this hub has not paired with you";

/// Redeem an invite for the key `endpoint`. Pins it on success.
pub fn pair<S: ShareLibrary>(
    store: &S,
    endpoint: &str,
    secret: &str,
    name: &str,
    addr: Option<&str>,
    my_name: &str,
) -> CoreResult<(Option<Peer>, Reply)> {
    let Some(secret) = unhex(secret) else {
        return Ok((None, Reply::refused("that invite is not valid")));
    };
    // Spent whether it works or not, and the same answer for used, expired
    // and invented: an invite is not something to probe.
    if !store.redeem_invite(&secret_hash(&secret), Timestamp::now())? {
        return Ok((None, Reply::refused("that invite is not valid")));
    }
    let id = store.pin_peer(endpoint, name, addr)?;
    let peer = store.get_peer(id)?;
    Ok((
        peer,
        Reply::ok(
            json!({ "name": my_name, "relay": store.relay_addr()? }),
            format!("paired as {name:?}"),
        ),
    ))
}

/// Answer a request from a paired peer.
pub fn answer<S: ShareLibrary>(
    store: &S,
    places: &Places,
    peer: &Peer,
    request: &Request,
    body: Vec<u8>,
) -> CoreResult<Reply> {
    match request {
        Request::Pair { .. } => Ok(Reply::refused("already paired")),
        Request::Shares => shares(store, peer),
        Request::List { share } => {
            let Some(share) = usable(store, peer, *share)? else {
                return Ok(Reply::refused(NO_SUCH_SHARE));
            };
            list(store, &share)
        }
        Request::Fetch { share, photo, size } => {
            let Some(share) = usable(store, peer, *share)? else {
                return Ok(Reply::refused(NO_SUCH_SHARE));
            };
            fetch(store, places, &share, photo, *size)
        }
        Request::Contribute { share, filename } => {
            let Some(share) = usable(store, peer, *share)? else {
                return Ok(Reply::refused(NO_SUCH_SHARE));
            };
            contribute(store, places, peer, &share, filename, body)
        }
    }
}

/// The share, if this peer may use it right now.
pub(crate) fn usable<S: ShareLibrary>(
    store: &S,
    peer: &Peer,
    id: i64,
) -> CoreResult<Option<Share>> {
    Ok(store
        .get_share(ShareId(id))?
        .filter(|s| s.peer == peer.id && s.revoked_at.is_none()))
}

/// Whether a photo may leave this hub through any share at all.
///
/// Not a filter the peer can see the edges of: what fails here is simply
/// absent from every list and count, and unfetchable by hash.
pub fn shareable(photo: &Photo) -> bool {
    photo.status == PhotoStatus::Active
        && photo.vault.is_none()
        && !matches!(
            photo.sensitivity_tier,
            SensitivityTier::Sensitive | SensitivityTier::Vaulted
        )
}

/// The photos a share holds, in album order.
pub(crate) fn contents<S: ShareLibrary>(store: &S, share: &Share) -> CoreResult<Vec<Photo>> {
    let mut out = Vec::new();
    for id in store.album_photos(share.album)? {
        if let Some(photo) = store.get_photo(id)? {
            if shareable(&photo) {
                out.push(photo);
            }
        }
    }
    Ok(out)
}

pub(crate) fn describe<S: ShareLibrary>(store: &S, share: &Share) -> CoreResult<Value> {
    let album = store.get_album(share.album)?;
    Ok(json!({
        "id": share.id.0,
        "album": album.map(|a| a.name),
        "role": share.role,
        "content": share.content,
        "memory": share.memory,
    }))
}

fn shares<S: ShareLibrary>(store: &S, peer: &Peer) -> CoreResult<Reply> {
    let mut out = Vec::new();
    for share in store.shares_for_peer(peer.id)? {
        let mut described = describe(store, &share)?;
        described["photos"] = json!(contents(store, &share)?.len());
        out.push(described);
    }
    let n = out.len();
    // Where to collect from while this hub is offline, if it leaves things
    // anywhere.
    let relay = store.relay_addr()?;
    Ok(Reply::ok(
        json!({ "shares": out, "relay": relay }),
        format!("{n} shares"),
    ))
}

/// What a share says about each of its photos: the metadata its memory
/// dial allows, and nothing else. The same answer a live list gives and a
/// relay manifest carries.
pub(crate) fn entries<S: ShareLibrary>(
    store: &S,
    share: &Share,
) -> CoreResult<Vec<(Photo, Value)>> {
    let mut out = Vec::new();
    for photo in contents(store, share)? {
        let mut entry = json!({
            "photo": photo.content_hash.to_hex(),
            "taken_at": photo.taken_at.map(|t| t.0),
            "mime": photo.mime,
            "width": photo.width,
            "height": photo.height,
        });
        if share.memory >= MemoryLevel::Facts {
            if let Some(location) = store.get_location(photo.id)? {
                entry["place"] = json!(location.place_name);
                entry["area"] = json!(location.admin_area);
            }
        }
        if share.memory >= MemoryLevel::Rich {
            // A stand-in's caption is a placeholder, not something the library
            // knows; it does not leave the hub dressed as a description.
            let caption = store
                .captions_for(photo.id)?
                .into_iter()
                .find(|c| !c.model.starts_with("mock"))
                .map(|c| c.text);
            entry["caption"] = json!(caption);
        }
        out.push((photo, entry));
    }
    Ok(out)
}

fn list<S: ShareLibrary>(store: &S, share: &Share) -> CoreResult<Reply> {
    let photos: Vec<Value> = entries(store, share)?.into_iter().map(|(_, e)| e).collect();
    let n = photos.len();
    Ok(Reply::ok(
        json!({ "share": describe(store, share)?, "photos": photos }),
        format!("{n} photos"),
    ))
}

fn fetch<S: ShareLibrary>(
    store: &S,
    places: &Places,
    share: &Share,
    photo: &str,
    size: Size,
) -> CoreResult<Reply> {
    // The same answer for a hash that is not in the library, not in this
    // album, or held back from sharing: none of those photos exist here.
    const GONE: &str = "no such photo";
    let Ok(hash) = ContentHash::from_hex(photo) else {
        return Ok(Reply::refused(GONE));
    };
    let Some(found) = store.find_by_content_hash(&hash)? else {
        return Ok(Reply::refused(GONE));
    };
    if !shareable(&found) || !store.album_photos(share.album)?.contains(&found.id) {
        return Ok(Reply::refused(GONE));
    }
    let allowed = match size {
        Size::Thumb => share.content >= ContentLevel::Thumbnails,
        Size::Full => share.content >= ContentLevel::Full,
    };
    if !allowed {
        return Ok(Reply::refused(match share.content {
            ContentLevel::None => "this share carries no pictures",
            _ => "this share carries previews only",
        }));
    }
    let path = match size {
        Size::Thumb => places
            .thumbs
            .ensure_from_file(&hash, Path::new(&found.file_path))?,
        Size::Full => PathBuf::from(&found.file_path),
    };
    let bytes = std::fs::read(&path)?;
    let mime = match size {
        Size::Thumb => "image/jpeg".to_string(),
        Size::Full => found.mime.clone(),
    };
    let mut reply = Reply::ok(
        json!({ "mime": mime }),
        format!(
            "{} {:?} ({} bytes)",
            &photo[..12.min(photo.len())],
            size,
            bytes.len()
        ),
    );
    reply.body = bytes;
    Ok(reply)
}

pub(crate) fn contribute<S: ShareLibrary>(
    store: &S,
    places: &Places,
    peer: &Peer,
    share: &Share,
    filename: &str,
    body: Vec<u8>,
) -> CoreResult<Reply> {
    if !share.role.may_contribute() {
        return Ok(Reply::refused("this share does not take contributions"));
    }
    if body.is_empty() {
        return Ok(Reply::refused("nothing was sent"));
    }
    let hash = blake3::hash(&body).to_hex();
    let dir = places.received.join(format!("peer-{}", peer.id.0));
    std::fs::create_dir_all(&dir)?;
    // The contributor's name for the file, made safe to write, behind the
    // start of its hash so two peers' `IMG_0001.jpg` never collide.
    let safe: String = Path::new(filename)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("photo")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = dir.join(format!("{}-{safe}", &hash[..12]));
    std::fs::write(&path, &body)?;

    let indexer = tessera_index::ingest::Indexer::new(store).with_thumbnails(places.thumbs.clone());
    let id: PhotoId = match indexer.ingest_file(&path)? {
        tessera_index::ingest::Outcome::Imported(id)
        | tessera_index::ingest::Outcome::Unreadable(id)
        | tessera_index::ingest::Outcome::Moved(id) => {
            store.record_contribution(id, peer.id, share.id)?;
            id
        }
        tessera_index::ingest::Outcome::SkippedDuplicate => {
            // The owner already has these bytes, and our copy goes. What
            // happens to theirs is the owner's business, not the sender's: a
            // photo of the owner's own does not join a shared album — and
            // carry its places and descriptions to every other member —
            // because someone uploaded the same file. Only one a peer
            // brought in the first place may be added again.
            let _ = std::fs::remove_file(&path);
            let existing = store.find_by_content_hash(&ContentHash::from_hex(&hash)?)?;
            if let Some(existing) = existing {
                if shareable(&existing) && store.contributed_by(existing.id)?.is_some() {
                    store.add_photo_to_album(
                        share.album,
                        existing.id,
                        Some(&format!("peer:{}", peer.id.0)),
                    )?;
                }
            }
            return Ok(Reply::ok(
                json!({ "photo": hash.to_string() }),
                format!("received {safe} ({} bytes), already held", body.len()),
            ));
        }
    };
    store.add_photo_to_album(share.album, id, Some(&format!("peer:{}", peer.id.0)))?;
    Ok(Reply::ok(
        json!({ "photo": hash.to_string() }),
        format!("received {safe} ({} bytes)", body.len()),
    ))
}
