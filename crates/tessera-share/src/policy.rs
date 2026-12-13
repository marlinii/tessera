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
//!    existed all get the same answer (*no such share*), so a peer learns
//!    nothing about what else this hub holds.
//! 3. **Which photos.** What the share's scope selects (albums, places,
//!    dates, tags, folders, less its exclusions), and then less everything
//!    the owner has put beyond sharing: anything in a vault, anything tiered
//!    sensitive, and anything no longer in the library. No scope reaches
//!    past that, except into a vault, and only one the scope names, only
//!    while it is unlocked, and only live: a vault's photos are never left
//!    on a relay. They are not refused; they are not there: not listed, not
//!    counted, not fetchable by hash (spec §9.5). The scope itself never
//!    leaves the hub: the peer sees the share's name, never what it leaves
//!    out or which folders it reads.
//! 4. **How much of each.** The content dial decides which pixels, the
//!    memory dial which facts. Face and person data is never sent at any
//!    level (Design Law 7). The one thing the face layer tells a share is
//!    *which* photos show a person its scope names (evaluated in storage,
//!    on this hub), and the name of that person, for the owner's screen.
//!    Taking a person in takes only photos the owner confirmed; leaving one
//!    out fails closed (see `Selection`).
//! 5. **What they may add.** Only a contributing role may send a photo in,
//!    and it lands in the share's landing album, marked with who sent it.
//! 6. **Whether their agents may ask.** A peer's agent searches a share
//!    only when the owner turned that on for the share (spec §8.7), and
//!    only by what the memory dial already lets the peer read.
//! 7. **What they may take out.** Only a space's members who may add, and
//!    only out of the space: the photo stays in the owner's library. One
//!    who may add takes out only what they added; one who may also remove
//!    takes out anything. A photo they could not see is not one they can
//!    remove.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use tessera_core::{
    AlbumId, AlbumKind, AlbumStore, AppearanceStore, CaptionStore, ContentHash, ContentLevel,
    DecodeStore, EditStore, FaceStore, JobStore, MemoryLevel, NewShare, Peer, Photo, PhotoId,
    PhotoStatus, PhotoStore, RelayStore, Result as CoreResult, Role, Scope, SensitivityTier, Share,
    ShareId, ShareStore, SpaceId, Timestamp, VaultStore,
};
use tessera_index::thumbnail::ThumbnailCache;

use crate::invite::{secret_hash, unhex};
use crate::wire::{Question, Request, Size};

/// Everything the owner's hub needs to answer a peer.
pub trait ShareLibrary:
    PhotoStore
    + AlbumStore
    + AppearanceStore
    + CaptionStore
    + ShareStore
    + RelayStore
    + JobStore
    + DecodeStore
    + VaultStore
    + FaceStore
    + EditStore
{
}

impl<T> ShareLibrary for T where
    T: PhotoStore
        + AlbumStore
        + AppearanceStore
        + CaptionStore
        + ShareStore
        + RelayStore
        + JobStore
        + DecodeStore
        + VaultStore
        + FaceStore
        + EditStore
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

/// The answer to an invite redeemed by a hub already paired.
pub const ALREADY_PAIRED: &str = "already paired";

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
        Request::Pair { addr, .. } => {
            // Not a second pairing, but where a hub already paired says it
            // is now, which the transport just proved by reaching us from
            // that key. Nothing else about the peer changes.
            let mut reply = Reply::refused(ALREADY_PAIRED);
            if let Some(addr) = addr {
                store.pin_peer(&peer.endpoint, &peer.name, Some(addr))?;
                reply.detail = "already paired; noted where they are now".into();
            }
            Ok(reply)
        }
        // Answered by the hub before any peer is looked up (see `code`).
        Request::Code { .. } => Ok(Reply::refused("a pairing code is answered elsewhere")),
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
        Request::Ask { share, question } => {
            let Some(share) = usable(store, peer, *share)? else {
                return Ok(Reply::refused(NO_SUCH_SHARE));
            };
            ask(store, &share, question)
        }
        Request::Remove { share, photo } => {
            let Some(share) = usable(store, peer, *share)? else {
                return Ok(Reply::refused(NO_SUCH_SHARE));
            };
            remove(store, &share, photo)
        }
        Request::Look { share, photo } => {
            let Some(share) = usable(store, peer, *share)? else {
                return Ok(Reply::refused(NO_SUCH_SHARE));
            };
            look(store, places, &share, photo)
        }
        Request::Summary { share } => {
            let Some(share) = usable(store, peer, *share)? else {
                return Ok(Reply::refused(NO_SUCH_SHARE));
            };
            summary(store, &share)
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

/// Whether a photo may leave this hub through any share that does not
/// name its vault: that is, through almost every share.
///
/// Not a filter the peer can see the edges of: what fails here is simply
/// absent from every list and count, and unfetchable by hash.
pub fn shareable(photo: &Photo) -> bool {
    photo.vault.is_none() && may_ever_leave(photo)
}

/// What no share reaches past, vault or not: a photo no longer in the
/// library, or one tiered sensitive.
fn may_ever_leave(photo: &Photo) -> bool {
    photo.status == PhotoStatus::Active
        && !matches!(
            photo.sensitivity_tier,
            SensitivityTier::Sensitive | SensitivityTier::Vaulted
        )
}

/// Where an answer is going.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reach {
    /// To a peer asking now, while this hub is running.
    Live,
    /// Onto a relay, to be read while this hub may be off.
    Relay,
}

/// Whether a photo the scope selects may go out through it.
///
/// A photo in a vault goes out only through a selection that names its
/// vault, only while that vault is unlocked, and only live. The lock is the
/// same lock the owner turns for their own screen and for agents: the share
/// says *who* may look, the lock says *whether anyone can*. Never onto a
/// relay: what waits there is read while the owner is away, and a vault is
/// sealed again by then (on restart by default), so it would be serving
/// what the lock had closed.
fn admits<S: ShareLibrary>(
    store: &S,
    scope: &Scope,
    photo: &Photo,
    reach: Reach,
    unlocked: &[tessera_core::VaultId],
) -> CoreResult<bool> {
    if !may_ever_leave(photo) && !chosen_sensitive(scope, photo) {
        return Ok(false);
    }
    let Some(vault) = photo.vault else {
        return Ok(true);
    };
    if reach == Reach::Relay || !unlocked.contains(&vault) {
        return Ok(false);
    }
    let into_vault = Scope {
        include: scope
            .include
            .iter()
            .filter(|s| s.vault == Some(vault))
            .cloned()
            .collect(),
        exclude: scope.exclude.clone(),
        sensitive: scope.sensitive.clone(),
    };
    Ok(!into_vault.include.is_empty() && store.in_scope(&into_vault, photo.id)?)
}

/// A sensitive photo the owner chose, by itself, to send through this
/// scope (spec §9.1), and still in the library. Never a vaulted one.
fn chosen_sensitive(scope: &Scope, photo: &Photo) -> bool {
    photo.status == PhotoStatus::Active
        && photo.sensitivity_tier == SensitivityTier::Sensitive
        && scope.sensitive.contains(&photo.id)
}

/// The sensitive photos a scope takes in and holds back, because the owner
/// has not chosen to send them: what the owner picks from, never a peer.
/// A vault's are not among them: a vault decides for its own.
pub fn sensitive_held<S: ShareLibrary>(store: &S, scope: &Scope) -> CoreResult<Vec<Photo>> {
    Ok(store
        .scope_photos(scope)?
        .into_iter()
        .filter(|p| {
            p.status == PhotoStatus::Active
                && p.vault.is_none()
                && p.sensitivity_tier == SensitivityTier::Sensitive
                && !scope.sensitive.contains(&p.id)
        })
        .collect())
}

/// The photos a share holds, oldest first.
pub(crate) fn contents<S: ShareLibrary>(
    store: &S,
    share: &Share,
    reach: Reach,
) -> CoreResult<Vec<Photo>> {
    holds(store, &share.scope, reach)
}

/// The photos a scope would share right now, oldest first: what it selects,
/// less everything held back from sharing. What the owner is shown before
/// granting, and exactly what a peer would then see.
pub fn holds<S: ShareLibrary>(store: &S, scope: &Scope, reach: Reach) -> CoreResult<Vec<Photo>> {
    holds_with(store, scope, reach, &store.unlocked_vaults()?)
}

/// What a scope holds now, and how many more photos it would hold live if
/// every vault it names were unlocked: for the owner, so that a share of a
/// sealed vault reads as sealed, not as empty. Never for a peer.
pub fn holds_and_sealed<S: ShareLibrary>(
    store: &S,
    scope: &Scope,
) -> CoreResult<(Vec<Photo>, usize)> {
    let unlocked = store.unlocked_vaults()?;
    let mut now = Vec::new();
    let mut sealed = 0;
    // One pass over the selection: a photo held back only by a lock the
    // scope names is counted as sealed, not looked up a second time.
    for photo in store.scope_photos(scope)? {
        if admits(store, scope, &photo, Reach::Live, &unlocked)? {
            now.push(photo);
        } else if let Some(v) = photo.vault.filter(|v| !unlocked.contains(v)) {
            if admits(store, scope, &photo, Reach::Live, &[v])? {
                sealed += 1;
            }
        }
    }
    Ok((now, sealed))
}

fn holds_with<S: ShareLibrary>(
    store: &S,
    scope: &Scope,
    reach: Reach,
    unlocked: &[tessera_core::VaultId],
) -> CoreResult<Vec<Photo>> {
    let mut out = Vec::new();
    for photo in store.scope_photos(scope)? {
        if admits(store, scope, &photo, reach, unlocked)? {
            out.push(photo);
        }
    }
    Ok(out)
}

/// A share as its peer sees it: the owner's name for it and the dials,
/// and in a space who else is in it. Not the scope: its exclusions would
/// say what is being kept back.
pub(crate) fn describe<S: ShareLibrary>(store: &S, share: &Share) -> CoreResult<Value> {
    let mut described = json!({
        "id": share.id.0,
        "name": share.name,
        "role": share.role,
        "content": share.content,
        "memory": share.memory,
        "agents": share.agents,
        "space": share.space.is_some(),
    });
    if share.space.is_some() {
        described["members"] = json!(members(store, share)?);
    }
    Ok(described)
}

/// The space's other members, by the names their hubs paired under, and
/// what each may do. Not the asker; not the owner, whom they know already.
fn members<S: ShareLibrary>(store: &S, share: &Share) -> CoreResult<Vec<Value>> {
    let mut out = Vec::new();
    for other in store.list_shares()? {
        if other.space != share.space || other.revoked_at.is_some() || other.peer == share.peer {
            continue;
        }
        if let Some(peer) = store.get_peer(other.peer)? {
            out.push(json!({ "name": peer.name, "role": other.role }));
        }
    }
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(out)
}

fn shares<S: ShareLibrary>(store: &S, peer: &Peer) -> CoreResult<Reply> {
    let mut out = Vec::new();
    for share in store.shares_for_peer(peer.id)? {
        let mut described = describe(store, &share)?;
        described["photos"] = json!(contents(store, &share, Reach::Live)?.len());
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
    reach: Reach,
) -> CoreResult<Vec<(Photo, Value)>> {
    let mut out = Vec::new();
    for photo in contents(store, share, reach)? {
        let mut entry = json!({
            "photo": photo.content_hash.to_hex(),
            "taken_at": photo.taken_at.map(|t| t.0),
            "mime": photo.mime,
            "width": photo.width,
            "height": photo.height,
        });
        // In a space, whose each photo is: the member's own, another
        // member's by the name their hub paired under, or (said by
        // saying nothing) the owner's.
        if share.space.is_some() {
            match store.contributed_by(photo.id)? {
                Some(by) if by == share.peer => entry["mine"] = json!(true),
                Some(by) => {
                    let name = store.get_peer(by)?.map(|p| p.name);
                    entry["by"] = json!(name.unwrap_or_else(|| FORMER.to_string()));
                }
                None => {}
            }
        }
        // Whether a picture was made rather than taken is said with every
        // share, whatever else it carries: a preview has no room for a content credential, and a
        // generated picture must not arrive looking like a photograph
        // (Design Law 8).
        if let Some(made) = store.derivation_of(photo.id)? {
            entry["made"] = json!(if made.generated {
                "generated"
            } else {
                "edited"
            });
        }
        if share.memory >= MemoryLevel::Facts {
            if let Some(location) = store.get_location(photo.id)? {
                entry["place"] = json!(location.place_name);
                entry["area"] = json!(location.admin_area);
            }
            // How good a photograph it is: a fact about it, like where, and
            // what lets a member's story choose the best rather than spread.
            if let Some(a) = store.appearance_for(photo.id)? {
                entry["score"] = json!((a.aesthetic * 100.0).round() / 100.0);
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
    let photos: Vec<Value> = entries(store, share, Reach::Live)?
        .into_iter()
        .map(|(_, e)| e)
        .collect();
    let n = photos.len();
    Ok(Reply::ok(
        json!({ "share": describe(store, share)?, "photos": photos }),
        format!("{n} photos"),
    ))
}

/// The refusal for an agent's question to a share the owner has not let
/// agents into.
pub const AGENTS_NOT_ALLOWED: &str = "the owner has not let agents search this share";

/// How many photos one answer to an agent carries when it does not say,
/// and at most.
const ANSWER_DEFAULT: usize = 20;
const ANSWER_MAX: usize = 100;

/// Answer a peer's agent: which of the share's photos fit the question.
///
/// It searches only what [`entries`] would hand the peer anyway (a place
/// only when the share carries facts, a description only when it carries
/// rich memory), so an agent learns nothing its person could not read by
/// looking. A question that needs more than the share carries is refused
/// rather than answered with nothing, which would read as "none of these".
fn ask<S: ShareLibrary>(store: &S, share: &Share, question: &Question) -> CoreResult<Reply> {
    if !share.agents {
        return Ok(Reply::refused(AGENTS_NOT_ALLOWED));
    }
    let wanted = |s: &Option<String>| {
        s.as_deref()
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
    };
    let (text, place) = (wanted(&question.text), wanted(&question.place));
    if (text.is_some() || place.is_some()) && share.memory < MemoryLevel::Facts {
        return Ok(Reply::refused(
            "this share carries no places or descriptions to search",
        ));
    }
    let words: Vec<&str> = text
        .as_deref()
        .map_or(Vec::new(), |t| t.split_whitespace().collect());
    let field = |e: &Value, k: &str| e[k].as_str().unwrap_or_default().to_lowercase();
    let fits = |e: &Value| {
        let taken = e["taken_at"].as_i64();
        if question.from.is_some_and(|f| taken.is_none_or(|t| t < f))
            || question.to.is_some_and(|b| taken.is_none_or(|t| t >= b))
        {
            return false;
        }
        let (town, area) = (field(e, "place"), field(e, "area"));
        if let Some(p) = &place {
            if town != *p && area != *p && !area.ends_with(&format!(", {p}")) {
                return false;
            }
        }
        let said = format!("{town} {area} {}", field(e, "caption"));
        words.iter().all(|w| said.contains(w))
    };
    let matched: Vec<Value> = entries(store, share, Reach::Live)?
        .into_iter()
        .map(|(_, e)| e)
        .filter(fits)
        .collect();
    let total = matched.len();
    let limit = question
        .limit
        .unwrap_or(ANSWER_DEFAULT)
        .clamp(1, ANSWER_MAX);
    let photos: Vec<Value> = matched.into_iter().take(limit).collect();
    let n = photos.len();
    Ok(Reply::ok(
        json!({ "share": describe(store, share)?, "total": total, "photos": photos }),
        format!("{}: {n} of {total} photos", question.describe()),
    ))
}

/// How many places and days a summary names at most.
const SUMMARY_PLACES: usize = 10;
const SUMMARY_DAYS: usize = 5;

/// Answer a peer's agent asking what a share holds, in sum: the count, the
/// span, photos a month, and, when the share carries facts, the places
/// most photographed and the busiest days. Counted from exactly what
/// [`entries`] hands the peer, so a summary says nothing a list would not;
/// it only says it in fewer words.
fn summary<S: ShareLibrary>(store: &S, share: &Share) -> CoreResult<Reply> {
    use std::collections::BTreeMap;

    if !share.agents {
        return Ok(Reply::refused(AGENTS_NOT_ALLOWED));
    }
    let entries: Vec<Value> = entries(store, share, Reach::Live)?
        .into_iter()
        .map(|(_, e)| e)
        .collect();
    let total = entries.len();
    let times: Vec<i64> = entries
        .iter()
        .filter_map(|e| e["taken_at"].as_i64())
        .collect();
    let mut months: BTreeMap<String, usize> = BTreeMap::new();
    for &t in &times {
        let (y, m, _) = civil_date(t);
        *months.entry(format!("{y}-{m:02}")).or_default() += 1;
    }
    let mut header = json!({
        "share": describe(store, share)?,
        "photos": total,
        "undated": total - times.len(),
        "first": times.iter().min(),
        "last": times.iter().max(),
        "months": months
            .into_iter()
            .map(|(month, photos)| json!({ "month": month, "photos": photos }))
            .collect::<Vec<_>>(),
    });
    if share.memory >= MemoryLevel::Facts {
        // Places by (town, area), most photographed first; ties by name so
        // the same share always reads the same.
        let mut places: BTreeMap<(String, String), (usize, i64, i64)> = BTreeMap::new();
        // Days by date: how many, and the place most of them were taken.
        let mut days: BTreeMap<String, (usize, BTreeMap<String, usize>)> = BTreeMap::new();
        for e in &entries {
            let town = e["place"].as_str().unwrap_or_default().to_string();
            let area = e["area"].as_str().unwrap_or_default().to_string();
            let taken = e["taken_at"].as_i64();
            if !town.is_empty() || !area.is_empty() {
                let slot = places
                    .entry((town.clone(), area))
                    .or_insert((0, i64::MAX, i64::MIN));
                slot.0 += 1;
                if let Some(t) = taken {
                    slot.1 = slot.1.min(t);
                    slot.2 = slot.2.max(t);
                }
            }
            if let Some(t) = taken {
                let (y, m, d) = civil_date(t);
                let day = days.entry(format!("{y}-{m:02}-{d:02}")).or_default();
                day.0 += 1;
                if !town.is_empty() {
                    *day.1.entry(town).or_default() += 1;
                }
            }
        }
        let mut places: Vec<_> = places.into_iter().collect();
        places.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| a.0.cmp(&b.0)));
        let when = |t: i64| (t != i64::MAX && t != i64::MIN).then_some(t);
        header["places"] = json!(places
            .into_iter()
            .take(SUMMARY_PLACES)
            .map(|((place, area), (photos, first, last))| json!({
                "place": (!place.is_empty()).then_some(place),
                "area": (!area.is_empty()).then_some(area),
                "photos": photos,
                "first": when(first),
                "last": when(last),
            }))
            .collect::<Vec<_>>());
        let mut days: Vec<_> = days.into_iter().collect();
        days.sort_by(|a, b| b.1 .0.cmp(&a.1 .0).then_with(|| a.0.cmp(&b.0)));
        header["busiest_days"] = json!(days
            .into_iter()
            .take(SUMMARY_DAYS)
            .map(|(day, (photos, towns))| {
                let place = towns
                    .into_iter()
                    .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
                    .map(|(t, _)| t);
                json!({ "day": day, "photos": photos, "place": place })
            })
            .collect::<Vec<_>>());
    }
    Ok(Reply::ok(
        header,
        format!("an agent asked for a summary: {total} photos"),
    ))
}

/// The same answer for a hash that is not in the library, not in this
/// share, or held back from sharing: none of those photos exist here.
const GONE: &str = "no such photo";

/// A photo the share holds right now, by its hash.
fn held<S: ShareLibrary>(store: &S, share: &Share, photo: &str) -> CoreResult<Option<Photo>> {
    let Ok(hash) = ContentHash::from_hex(photo) else {
        return Ok(None);
    };
    let Some(found) = store.find_by_content_hash(&hash)? else {
        return Ok(None);
    };
    let holds = store.in_scope(&share.scope, found.id)?
        && admits(
            store,
            &share.scope,
            &found,
            Reach::Live,
            &store.unlocked_vaults()?,
        )?;
    Ok(holds.then_some(found))
}

/// The refusal for an agent looking at a share that carries no pictures.
pub const NO_PICTURES_FOR_AGENTS: &str = "this share carries no pictures for agents to look at";

/// A peer's agent looking at one photo: its preview, when the owner let
/// agents into the share and the share carries pictures. The same photo
/// rules as a person's fetch (scope, vaults, sensitivity), because it *is*
/// that fetch, at preview size, recorded as the agent's.
fn look<S: ShareLibrary>(
    store: &S,
    places: &Places,
    share: &Share,
    photo: &str,
) -> CoreResult<Reply> {
    if !share.agents {
        return Ok(Reply::refused(AGENTS_NOT_ALLOWED));
    }
    if share.content < ContentLevel::Thumbnails {
        return Ok(Reply::refused(NO_PICTURES_FOR_AGENTS));
    }
    let mut reply = fetch(store, places, share, photo, Size::Thumb)?;
    if reply.allowed {
        reply.detail = format!(
            "an agent looked at {} ({} bytes)",
            &photo[..12.min(photo.len())],
            reply.body.len()
        );
    }
    Ok(reply)
}

fn fetch<S: ShareLibrary>(
    store: &S,
    places: &Places,
    share: &Share,
    photo: &str,
    size: Size,
) -> CoreResult<Reply> {
    let Some(found) = held(store, share, photo)? else {
        return Ok(Reply::refused(GONE));
    };
    let hash = found.content_hash;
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
    let bytes = match size {
        Size::Thumb => places
            .thumbs
            .jpeg_from_file(&hash, Path::new(&found.file_path))?,
        Size::Full => {
            let keep = store.keeps_location(share.id)?;
            match original_to_send(Path::new(&found.file_path), keep)? {
                Ok(bytes) => bytes,
                Err(why) => return Ok(Reply::refused(&why)),
            }
        }
    };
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

/// What of a photo's original leaves this computer: its bytes, with where
/// it was taken removed (`tessera_index::location`) unless the owner keeps
/// it. A share tells a peer at most the town; the file must not tell them
/// the spot. An original whose location cannot be removed safely does not
/// leave: `Err` says why.
pub fn original_to_send(path: &Path, keep_location: bool) -> CoreResult<Result<Vec<u8>, String>> {
    let bytes = tessera_core::sealed::read(path)?;
    if keep_location {
        return Ok(Ok(bytes));
    }
    Ok(match tessera_index::location::strip(&bytes) {
        Ok(tessera_index::location::Stripped::Nothing) => Ok(bytes),
        Ok(tessera_index::location::Stripped::Removed(stripped)) => Ok(stripped),
        Err(unsure) => Err(format!(
            "where this photo was taken could not be removed safely ({unsure}), so its original is not sent"
        )),
    })
}

/// Who added a photo to a space, when the hub that did is no longer
/// paired.
const FORMER: &str = "someone no longer paired";

/// The refusal for a member who may not take photos out.
pub const MAY_NOT_REMOVE: &str = "this share does not let you take photos out";

/// The refusal for a member who may take out only what they added.
pub const ONLY_YOUR_OWN: &str = "you can only take out photos you added";

/// Take a photo out of a space, for a member allowed to.
pub(crate) fn remove<S: ShareLibrary>(store: &S, share: &Share, photo: &str) -> CoreResult<Reply> {
    let Some(album) = share
        .landing
        .filter(|_| share.space.is_some() && share.role.may_contribute())
    else {
        return Ok(Reply::refused(MAY_NOT_REMOVE));
    };
    let Some(found) = held(store, share, photo)? else {
        return Ok(Reply::refused(GONE));
    };
    if !share.role.may_remove() && store.contributed_by(found.id)? != Some(share.peer) {
        return Ok(Reply::refused(ONLY_YOUR_OWN));
    }
    take_out_of_space(store, share.space, album, found.id)?;
    Ok(Reply::ok(
        json!({ "photo": photo }),
        format!("took {} out", &photo[..12.min(photo.len())]),
    ))
}

/// Take a photo out of a space: out of its album, and (in a space of
/// someone, where it may be there because it shows them) noted as taken
/// out. Never out of the owner's library.
pub fn take_out_of_space<S: ShareLibrary>(
    store: &S,
    space: Option<SpaceId>,
    album: AlbumId,
    photo: tessera_core::PhotoId,
) -> CoreResult<()> {
    store.remove_photo_from_album(album, photo)?;
    if let Some(space) = space.and_then(|s| store.get_space(s).transpose()) {
        let space = space?;
        if space.person.is_some() {
            store.take_out_of_space(space.id, photo)?;
        }
    }
    Ok(())
}

pub(crate) fn contribute<S: ShareLibrary>(
    store: &S,
    places: &Places,
    peer: &Peer,
    share: &Share,
    filename: &str,
    body: Vec<u8>,
) -> CoreResult<Reply> {
    let Some(landing) = share.landing.filter(|_| share.role.may_contribute()) else {
        return Ok(Reply::refused("this share does not take contributions"));
    };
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
    // Sealed, in an encrypted library, under a name that says nothing of
    // what it is or who sent it; the extension stays, for its format.
    let file = match tessera_core::sealed::name_in(&dir, &format!("received {hash}")) {
        Some(name) => match Path::new(&safe).extension().and_then(|e| e.to_str()) {
            Some(ext) => format!("{name}.{}", ext.to_ascii_lowercase()),
            None => name,
        },
        None => format!("{}-{safe}", &hash[..12]),
    };
    let path = dir.join(file);
    tessera_core::sealed::write(&path, &body)?;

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
            // photo of the owner's own does not join a shared album (and
            // carry its places and descriptions to every other member),
            // because someone uploaded the same file. Only one a peer
            // brought in the first place may be added again.
            let _ = std::fs::remove_file(&path);
            let existing = store.find_by_content_hash(&ContentHash::from_hex(&hash)?)?;
            if let Some(existing) = existing {
                if shareable(&existing) && store.contributed_by(existing.id)?.is_some() {
                    store.add_photo_to_album(
                        landing,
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
    store.add_photo_to_album(landing, id, Some(&format!("peer:{}", peer.id.0)))?;
    Ok(Reply::ok(
        json!({ "photo": hash.to_string() }),
        format!("received {safe} ({} bytes)", body.len()),
    ))
}

/// What the owner asks for when granting a share.
#[derive(Clone, Debug)]
pub struct Grant {
    /// The peer's name for it; made up from the scope when not given.
    pub name: Option<String>,
    /// Which photos.
    pub scope: Scope,
    /// Where contributions go; the first album the scope takes in, when a
    /// contributing share does not say.
    pub landing: Option<AlbumId>,
    /// Who.
    pub peer: tessera_core::PeerId,
    /// The dials.
    pub role: Role,
    /// See [`Share::content`].
    pub content: ContentLevel,
    /// See [`Share::memory`].
    pub memory: MemoryLevel,
    /// See [`Share::agents`].
    pub agents: bool,
}

/// A scope the owner may grant, tidied, with its landing album and the name
/// the peer will see.
struct Checked {
    scope: Scope,
    landing: Option<AlbumId>,
    name: String,
}

/// Everything a share must satisfy, made or changed: the rules [`grant`]
/// and [`edit`] both hold to.
fn check<S: ShareLibrary>(
    store: &S,
    scope: &Scope,
    landing: Option<AlbumId>,
    role: Role,
    name: Option<&str>,
) -> CoreResult<Checked> {
    let invalid = |m: &str| tessera_core::Error::InvalidData(m.to_string());
    let scope = scope.normalised().map_err(|m| invalid(&m))?;
    if scope.names_a_space() {
        return Err(invalid("what was taken out of a space is the space's own"));
    }
    for album in scope
        .include
        .iter()
        .chain(&scope.exclude)
        .filter_map(|s| s.album)
    {
        if store.get_album(album)?.is_none() {
            return Err(tessera_core::Error::not_found("album", album.0));
        }
    }
    for vault in scope
        .include
        .iter()
        .chain(&scope.exclude)
        .filter_map(|s| s.vault)
    {
        if store.get_vault(vault)?.is_none() {
            return Err(tessera_core::Error::not_found("vault", vault.0));
        }
    }
    for key in scope.people() {
        shareable_person(store, key)?;
    }
    // A sensitive photo goes only by the owner's choice, and only one the
    // share takes in: the list cannot reach past the scope, nor into a vault.
    for id in &scope.sensitive {
        let ok = match store.get_photo(*id)? {
            Some(p) => {
                p.status == PhotoStatus::Active
                    && p.vault.is_none()
                    && p.sensitivity_tier == SensitivityTier::Sensitive
                    && store.in_scope(&scope, p.id)?
            }
            None => false,
        };
        if !ok {
            return Err(invalid(
                "only a sensitive photo this share takes in can be sent anyway",
            ));
        }
    }
    // Taking someone in tells whoever receives the photos who is in them,
    // so it waits for the owner's agreement to share people. Leaving
    // someone out only ever holds photos back, and is always allowed.
    let takes_in = scope.include.iter().any(|s| s.person.is_some());
    if takes_in {
        faces_agreed(store)?;
    }
    let landing = match landing {
        Some(a) if !scope.albums().any(|b| b == a) => {
            return Err(invalid(
                "contributions have to land in an album the share takes in",
            ))
        }
        Some(a) => Some(a),
        None => scope.albums().next(),
    };
    if role == Role::Curate {
        return Err(invalid("only a space's members may take photos out"));
    }
    if role.may_contribute() && landing.is_none() {
        return Err(invalid(
            "a share that takes contributions needs an album for them to land in",
        ));
    }
    let name =
        match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => n.to_string(),
            // The peer sees the share's name. The names the owner gave people
            // never leave the hub (Design Law 7), so a share that takes
            // someone in is called only what the owner writes for it.
            None if takes_in => return Err(invalid(
                "name this share: they see only what you write, never the name you gave the person",
            )),
            None => default_name(store, &scope)?,
        };
    Ok(Checked {
        scope,
        landing,
        name,
    })
}

/// Check a grant and store it. Every share is made through here.
///
/// The scope is tidied and must take something in; every album it names
/// must exist; a contributing share needs a landing album, and that album
/// must be one the scope takes in, or what a peer adds would vanish from
/// the share it was added to. Refusals are `InvalidData`, in words for the
/// owner.
pub fn grant<S: ShareLibrary>(store: &S, grant: Grant) -> CoreResult<ShareId> {
    let checked = check(
        store,
        &grant.scope,
        grant.landing,
        grant.role,
        grant.name.as_deref(),
    )?;
    store.create_share(&NewShare {
        name: checked.name,
        scope: checked.scope,
        landing: checked.landing,
        peer: grant.peer,
        role: grant.role,
        content: grant.content,
        memory: grant.memory,
        agents: grant.agents,
        space: None,
    })
}

/// What changing a share's scope does to what its peer holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Change {
    /// Photos the share holds now, before the change.
    pub before: usize,
    /// Photos it would hold after.
    pub after: usize,
    /// Of those, ones it does not hold now: the peer gains them.
    pub gained: usize,
    /// Ones it holds now and would not: the peer stops being able to fetch
    /// them; what it already received stays with it.
    pub lost: usize,
}

/// What a new scope would do to a live share, without doing it.
pub fn change<S: ShareLibrary>(store: &S, share: ShareId, scope: &Scope) -> CoreResult<Change> {
    let Some(found) = store.get_share(share)?.filter(|s| s.revoked_at.is_none()) else {
        return Err(tessera_core::Error::not_found("live share", share.0));
    };
    let scope = scope
        .normalised()
        .map_err(tessera_core::Error::InvalidData)?;
    let ids = |photos: Vec<Photo>| -> std::collections::HashSet<i64> {
        photos.into_iter().map(|p| p.id.0).collect()
    };
    let now = ids(holds(store, &found.scope, Reach::Live)?);
    let then = ids(holds(store, &scope, Reach::Live)?);
    Ok(Change {
        before: now.len(),
        after: then.len(),
        gained: then.difference(&now).count(),
        lost: now.difference(&then).count(),
    })
}

/// Change what a live share holds, and what its peer sees it called: by
/// the same rules a new share is made by. Not a space's member share: that
/// follows its space. The peer keeps what it already received (spec §9.3,
/// as cryptographic reality); a relay collection is filed by scope, so the
/// share moves to the collection of what it holds now, under its keys.
pub fn edit<S: ShareLibrary>(
    store: &S,
    share: ShareId,
    scope: &Scope,
    name: Option<&str>,
) -> CoreResult<Change> {
    let invalid = |m: &str| tessera_core::Error::InvalidData(m.to_string());
    let Some(found) = store.get_share(share)?.filter(|s| s.revoked_at.is_none()) else {
        return Err(tessera_core::Error::not_found("live share", share.0));
    };
    if found.space.is_some() {
        return Err(invalid("a member's share follows its space"));
    }
    // A contributing share keeps its landing album while the scope still
    // takes it in; otherwise the first album it does.
    let landing = found
        .landing
        .filter(|a| scope.include.iter().any(|s| s.album == Some(*a)));
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(&found.name);
    let checked = check(store, scope, landing, found.role, Some(name))?;
    let change = change(store, share, &checked.scope)?;
    if !store.set_share_scope(share, &checked.name, &checked.scope, checked.landing)? {
        return Err(tessera_core::Error::not_found("live share", share.0));
    }
    Ok(change)
}

/// Refused until the owner has agreed to share people: choosing photos by
/// who is in them tells whoever receives them who that is (see
/// [`tessera_core::may_share_people`]).
fn faces_agreed<S: ShareLibrary>(store: &S) -> CoreResult<()> {
    if tessera_core::may_share_people(store)? {
        return Ok(());
    }
    if !tessera_core::faces_on(store)? {
        return Err(tessera_core::Error::InvalidData(
            "faces are off, so no photo can be chosen by who is in it".into(),
        ));
    }
    Err(tessera_core::Error::InvalidData(
        "sharing photos by who is in them waits for your agreement to share people: \
         read it under Faces, or when you share"
            .into(),
    ))
}

/// A person is shared only by the owner's own word: someone they have
/// named, still known to the face layer. Not a number, not a guess.
fn shareable_person<S: ShareLibrary>(store: &S, key: &str) -> CoreResult<()> {
    let invalid = |m: &str| tessera_core::Error::InvalidData(m.to_string());
    match store.scope_person(key)? {
        None => Err(invalid(
            "that person is no longer known: faces were turned off since they were chosen",
        )),
        Some(p) if p.name.is_none() => {
            Err(invalid("name this person before choosing photos by them"))
        }
        Some(_) => Ok(()),
    }
}

/// Make one of the owner's albums into a space (spec §9.4), a space of
/// someone when `person` names them: then the space also holds every photo the
/// owner has confirmed shows them. Members are added one by one with
/// [`add_member`].
pub fn open_space<S: ShareLibrary>(
    store: &S,
    album: AlbumId,
    person: Option<&str>,
    content: ContentLevel,
    memory: MemoryLevel,
    agents: bool,
) -> CoreResult<SpaceId> {
    let Some(found) = store.get_album(album)? else {
        return Err(tessera_core::Error::not_found("album", album.0));
    };
    if found.kind != AlbumKind::Manual {
        return Err(tessera_core::Error::InvalidData(
            "a space is an album photos are put in by hand".into(),
        ));
    }
    let person = person
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_lowercase);
    if let Some(key) = &person {
        shareable_person(store, key)?;
        faces_agreed(store)?;
    }
    store.create_space(album, person.as_deref(), content, memory, agents)
}

/// Add a peer to a space, with a role: `View` for a share, `Contribute`
/// or `Curate` for a collaboration. Their share is named for the album and
/// carries the space's dials.
pub fn add_member<S: ShareLibrary>(
    store: &S,
    space: SpaceId,
    peer: tessera_core::PeerId,
    role: Role,
) -> CoreResult<ShareId> {
    let invalid = |m: &str| tessera_core::Error::InvalidData(m.to_string());
    let Some(space) = store.get_space(space)?.filter(|s| s.closed_at.is_none()) else {
        return Err(tessera_core::Error::not_found("space", space.0));
    };
    if role == Role::Admin {
        return Err(invalid("a member may view, add, or add and take out"));
    }
    // A new member of a space of someone is told who is in what: a new use.
    if space.person.is_some() {
        faces_agreed(store)?;
    }
    if store
        .shares_for_peer(peer)?
        .iter()
        .any(|s| s.space == Some(space.id))
    {
        return Err(invalid("they are already in this space"));
    }
    let name = store
        .get_album(space.album)?
        .map_or_else(|| "A space".into(), |a| a.name);
    store.create_share(&NewShare {
        name,
        scope: space.scope(),
        landing: Some(space.album),
        peer,
        role,
        content: space.content,
        memory: space.memory,
        agents: space.agents,
        space: Some(space.id),
    })
}

/// Change what a member of a space may do.
pub fn set_member_role<S: ShareLibrary>(store: &S, share: ShareId, role: Role) -> CoreResult<()> {
    let Some(found) = store
        .get_share(share)?
        .filter(|s| s.revoked_at.is_none() && s.space.is_some())
    else {
        return Err(tessera_core::Error::not_found("member", share.0));
    };
    if role == Role::Admin {
        return Err(tessera_core::Error::InvalidData(
            "a member may view, add, or add and take out".into(),
        ));
    }
    store.set_share_role(found.id, role)?;
    Ok(())
}

/// A name for a share made from what it takes in: album names, places,
/// tags, the last part of a folder, a span of dates. Never what it leaves
/// out, and never a whole path: this is what the peer reads.
pub fn default_name<S: ShareLibrary>(store: &S, scope: &Scope) -> CoreResult<String> {
    let month = |ms: i64| {
        let (y, m, _) = civil_date(ms);
        const NAMES: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        format!("{} {y}", NAMES[(m - 1) as usize])
    };
    let mut parts = Vec::new();
    for sel in &scope.include {
        let mut words = Vec::new();
        if let Some(a) = sel.album {
            words.push(
                store
                    .get_album(a)?
                    .map_or_else(|| "An album".into(), |a| a.name),
            );
        }
        if let Some(v) = sel.vault {
            words.push(
                store
                    .get_vault(v)?
                    .map_or_else(|| "A vault".into(), |v| v.name),
            );
        }
        if let Some(p) = &sel.place {
            words.push(p.clone());
        }
        if sel.person.is_some() {
            // Never the owner's name for them: a default name is what the
            // peer sees when the owner writes none, and the names given to
            // people never leave the hub (Design Law 7). `grant` asks for a
            // name instead; this is only what a preview says.
            words.push("Someone".into());
        }
        if let Some(t) = &sel.tag {
            words.push(format!("#{t}"));
        }
        if let Some(f) = &sel.folder {
            let last = f
                .rsplit(['/', '\\'])
                .find(|p| !p.is_empty())
                .unwrap_or("Folder");
            words.push(last.to_string());
        }
        match (sel.taken_from, sel.taken_to) {
            (Some(a), Some(b)) => {
                let (a, b) = (month(a), month(b - 1));
                words.push(if a == b { a } else { format!("{a} – {b}") });
            }
            (Some(a), None) => words.push(format!("since {}", month(a))),
            (None, Some(b)) => words.push(format!("until {}", month(b - 1))),
            (None, None) => {}
        }
        parts.push(words.join(", "));
    }
    Ok(if parts.is_empty() {
        "Shared photos".into()
    } else {
        parts.join(" + ")
    })
}

/// The UTC year, month and day of a Unix-ms time.
pub(crate) fn civil_date(ms: i64) -> (i64, i64, i64) {
    let (y, m, d) = Timestamp(ms).civil();
    (y, i64::from(m), i64::from(d))
}
