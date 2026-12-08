//! The library's side: where its phones' photos come in.
//!
//! A [`Desk`] answers the phone protocol on the hub's own endpoint. It makes
//! the one-time invites the app shows, pairs the phones that redeem them,
//! tells a phone what the library lacks, and takes photos in chunk by chunk
//! — each chunk written before it is acknowledged, so a phone that is cut
//! off starts again where it stopped. A finished photo is checked against
//! its hash, kept under the phone's folder in the library's `phones/`, and
//! handed to the library ([`Intake`]) to be taken in like any other.
//!
//! In an encrypted library that folder is sealed like the library's other
//! own folders: every chunk and every photo is written through
//! `tessera_core::sealed`, encrypted under the library key, and the photos
//! are named so the name says nothing.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::protocol::{AcceptError, ProtocolHandler};
use iroh::EndpointAddr;
use serde_json::{json, Value};
use tessera_core::{sealed, ContentHash, Phone, PhoneStore};

use crate::invite::{secret_hash, PhoneInvite};
use crate::wire::{no, ok, Request};
use crate::{SyncError, MAX_ASK, MAX_CHUNK, MAX_FILE, NOT_PAIRED};

/// Where unfinished photos wait, under a phone's folder.
const INCOMING: &str = ".incoming";

/// What became of a photo the library was handed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Taken {
    /// Taken in, as this photo.
    Photo(i64),
    /// The library had it already, by another road; the file can go.
    Had,
}

/// How the library takes in a photo a phone sent: what the server does with
/// any new file — read it, hash it, file it, and look at it.
pub trait Intake: Send + Sync + 'static {
    /// Take in the file at `path`, sent by `phone`.
    fn take_in(&self, phone: &Phone, path: &Path) -> Result<Taken, String>;
}

struct Open {
    hash: String,
    until: Instant,
}

/// The library's side of the phone protocol.
pub struct Desk<S, I> {
    store: Arc<S>,
    intake: I,
    root: PathBuf,
    name: String,
    invites: Mutex<Vec<Open>>,
    busy: Mutex<HashSet<String>>,
}

impl<S, I> std::fmt::Debug for Desk<S, I> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Desk")
            .field("root", &self.root)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Lock a mutex, carrying on past a thread that panicked holding it: what
/// is guarded here is a list, never left half-changed.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// One photo being written, by one request at a time.
struct Claim<'a> {
    busy: &'a Mutex<HashSet<String>>,
    key: String,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        lock(self.busy).remove(&self.key);
    }
}

impl<S: PhoneStore + Send + Sync + 'static, I: Intake> Desk<S, I> {
    /// A desk for the library in `store`, keeping its phones' photos under
    /// `root` (the library's `phones/`), for a hub called `name`.
    pub fn new(store: Arc<S>, intake: I, root: PathBuf, name: &str) -> Arc<Self> {
        Arc::new(Desk {
            store,
            intake,
            root,
            name: name.to_string(),
            invites: Mutex::new(Vec::new()),
            busy: Mutex::new(HashSet::new()),
        })
    }

    /// The folder phones' photos are kept under.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The handler to mount on the hub's endpoint under [`crate::ALPN`].
    pub fn handler(self: &Arc<Self>) -> Handler<S, I> {
        Handler(self.clone())
    }

    /// A one-time invite for a phone, good for `ttl`: the hub's address
    /// and relay as it gives them (`tessera_share::Hub::reach`).
    pub fn invite(
        &self,
        addr: EndpointAddr,
        relay_tls: Option<tessera_relay::tls::Pin>,
        ttl: Duration,
    ) -> Result<String, SyncError> {
        let invite = PhoneInvite::new(addr, &self.name, relay_tls)?;
        let mut open = lock(&self.invites);
        open.retain(|o| o.until > Instant::now());
        open.push(Open {
            hash: invite.secret_hash(),
            until: Instant::now() + ttl,
        });
        Ok(invite.encode())
    }

    /// Forget photos begun and not finished for longer than `older_than`:
    /// a phone that never came back, or that was unpaired.
    pub fn sweep(&self, older_than: Duration) -> std::io::Result<usize> {
        let Ok(phones) = std::fs::read_dir(&self.root) else {
            return Ok(0);
        };
        let mut swept = 0;
        for phone in phones.flatten() {
            let Ok(begun) = std::fs::read_dir(phone.path().join(INCOMING)) else {
                continue;
            };
            for photo in begun.flatten() {
                let stale = photo
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .is_some_and(|age| age > older_than);
                if stale {
                    std::fs::remove_dir_all(photo.path())?;
                    swept += 1;
                }
            }
        }
        Ok(swept)
    }

    async fn serve(
        self: Arc<Self>,
        endpoint: String,
        mut send: SendStream,
        mut recv: RecvStream,
    ) -> Result<(), SyncError> {
        let (header, body) = tessera_relay::frame::read(&mut recv, MAX_CHUNK).await?;
        let reply = match serde_json::from_value::<Request>(header) {
            Err(_) => no("that is not something a phone can ask"),
            Ok(request) => {
                let desk = self.clone();
                tokio::task::spawn_blocking(move || desk.answer(&endpoint, request, body))
                    .await
                    .unwrap_or_else(|_| no("the library failed answering that"))
            }
        };
        tessera_relay::frame::write(&mut send, &reply, &[]).await?;
        Ok(())
    }

    fn answer(&self, endpoint: &str, request: Request, body: Vec<u8>) -> Value {
        match self.try_answer(endpoint, request, body) {
            Ok(value) => ok(value),
            Err(Answer::No(why)) => no(&why),
            Err(Answer::Failed(e)) => no(&format!("the library could not do that: {e}")),
        }
    }

    fn try_answer(&self, endpoint: &str, request: Request, body: Vec<u8>) -> Result<Value, Answer> {
        let phone = match request {
            Request::Pair {
                secret,
                name,
                model,
            } => return self.pair(endpoint, &secret, &name, &model),
            _ => self
                .store
                .phone_by_endpoint(endpoint)?
                .ok_or_else(|| Answer::No(NOT_PAIRED.into()))?,
        };
        match request {
            Request::Pair { .. } => unreachable!("answered above"),
            Request::Hello { name, model } => {
                self.store.phone_seen(phone.id, &name, &model)?;
                Ok(json!({ "hub": self.name }))
            }
            Request::Have { hashes } => self.have(&phone, &hashes),
            Request::Put {
                hash,
                size,
                offset,
                name,
            } => self.put(&phone, &hash, size, offset, &name, &body),
        }
    }

    fn pair(&self, endpoint: &str, secret: &str, name: &str, model: &str) -> Result<Value, Answer> {
        let asked = secret_hash(secret);
        let redeemed = {
            let mut open = lock(&self.invites);
            open.retain(|o| o.until > Instant::now());
            match open.iter().position(|o| o.hash == asked) {
                Some(i) => {
                    open.remove(i);
                    true
                }
                None => false,
            }
        };
        if !redeemed {
            return Err(Answer::No(
                "that invite has been used or is out of date: show a new one on the Phones screen in Tessera"
                    .into(),
            ));
        }
        let folder = folder_for(name, endpoint);
        let phone = self.store.pair_phone(endpoint, name, model, &folder)?;
        Ok(json!({ "hub": self.name, "phone": phone.id.0 }))
    }

    fn have(&self, phone: &Phone, hashes: &[String]) -> Result<Value, Answer> {
        if hashes.len() > MAX_ASK {
            return Err(Answer::No(format!("ask about {MAX_ASK} photos at a time")));
        }
        let parsed = hashes
            .iter()
            .map(|h| ContentHash::from_hex(h))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Answer::No("that is not a photo's hash".into()))?;
        let have = self.store.has_content(&parsed)?;
        let mut partial = serde_json::Map::new();
        for (hash, had) in parsed.iter().zip(&have) {
            if !had {
                let begun = received(&self.incoming(phone, hash))?;
                if begun > 0 {
                    partial.insert(hash.to_hex(), begun.into());
                }
            }
        }
        Ok(json!({ "have": have, "partial": partial }))
    }

    fn put(
        &self,
        phone: &Phone,
        hash: &str,
        size: u64,
        offset: u64,
        name: &str,
        body: &[u8],
    ) -> Result<Value, Answer> {
        let hash = ContentHash::from_hex(hash)
            .map_err(|_| Answer::No("that is not a photo's hash".into()))?;
        if size == 0 || size > MAX_FILE {
            return Err(Answer::No(format!(
                "the library takes photos of up to {} MB",
                MAX_FILE / 1024 / 1024
            )));
        }
        let key = hash.to_hex();
        let _claim = {
            let mut busy = lock(&self.busy);
            if !busy.insert(key.clone()) {
                return Err(Answer::No("that photo is already being sent".into()));
            }
            Claim {
                busy: &self.busy,
                key,
            }
        };
        let dir = self.incoming(phone, &hash);
        if self.store.has_content(&[hash])?[0] {
            remove_dir(&dir)?;
            return Ok(json!({ "photo": null, "had": true }));
        }
        let so_far = received(&dir)?;
        // A chunk sent again, or one ahead of a gap: say where to go on from.
        if offset != so_far || body.is_empty() {
            return Ok(json!({ "next": so_far }));
        }
        let end = offset + body.len() as u64;
        if end > size {
            remove_dir(&dir)?;
            return Err(Answer::No("that is more than the photo's size".into()));
        }
        sealed::write(&dir.join(chunk_name(offset, body.len() as u64)), body)?;
        if end < size {
            return Ok(json!({ "next": end }));
        }

        // The last chunk: the whole photo, checked before anything is kept.
        let bytes = assemble(&dir)?;
        let arrived = blake3::hash(&bytes);
        if bytes.len() as u64 != size || arrived.as_bytes() != hash.as_bytes() {
            remove_dir(&dir)?;
            return Err(Answer::No(
                "the photo arrived damaged; it will be sent again".into(),
            ));
        }
        let path = self.place(phone, name, &hash)?;
        sealed::write(&path, &bytes)?;
        remove_dir(&dir)?;
        match self.intake.take_in(phone, &path) {
            Ok(Taken::Photo(id)) => {
                self.store.phone_sent(phone.id, &hash, size)?;
                Ok(json!({ "photo": id }))
            }
            Ok(Taken::Had) => {
                std::fs::remove_file(&path)?;
                self.store.phone_sent(phone.id, &hash, size)?;
                Ok(json!({ "photo": null, "had": true }))
            }
            Err(why) => {
                std::fs::remove_file(&path)?;
                Err(Answer::No(format!(
                    "the library could not take it in: {why}"
                )))
            }
        }
    }

    /// Where an unfinished photo's chunks wait.
    fn incoming(&self, phone: &Phone, hash: &ContentHash) -> PathBuf {
        self.root
            .join(&phone.folder)
            .join(INCOMING)
            .join(hash.to_hex())
    }

    /// Where a finished photo is kept: under its name on the phone, made
    /// unique — or, in a sealed folder, under a name that says nothing.
    fn place(&self, phone: &Phone, name: &str, hash: &ContentHash) -> Result<PathBuf, Answer> {
        let dir = self.root.join(&phone.folder);
        std::fs::create_dir_all(&dir)?;
        let name = file_name(name);
        let ext = extension(&name);
        if let Some(keyed) = sealed::name_in(&dir, &format!("phone photo {}", hash.to_hex())) {
            let keyed = match ext {
                Some(ext) => format!("{keyed}.{ext}"),
                None => keyed,
            };
            return Ok(dir.join(keyed));
        }
        let (stem, dot_ext) = match name.rfind('.') {
            Some(i) if i > 0 => (&name[..i], &name[i..]),
            _ => (name.as_str(), ""),
        };
        let first = dir.join(&name);
        if !first.exists() {
            return Ok(first);
        }
        for n in 2..10_000 {
            let next = dir.join(format!("{stem} ({n}){dot_ext}"));
            if !next.exists() {
                return Ok(next);
            }
        }
        Ok(dir.join(format!("{} {}{dot_ext}", stem, &hash.to_hex()[..12])))
    }
}

/// Why a request was not done: the phone's fault, or the library's.
enum Answer {
    No(String),
    Failed(String),
}

impl From<tessera_core::Error> for Answer {
    fn from(e: tessera_core::Error) -> Self {
        Answer::Failed(e.to_string())
    }
}

impl From<std::io::Error> for Answer {
    fn from(e: std::io::Error) -> Self {
        Answer::Failed(e.to_string())
    }
}

/// The desk, as the hub's endpoint mounts it.
pub struct Handler<S, I>(Arc<Desk<S, I>>);

impl<S, I> std::fmt::Debug for Handler<S, I> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Handler").field(&self.0).finish()
    }
}

impl<S: PhoneStore + Send + Sync + 'static, I: Intake> ProtocolHandler for Handler<S, I> {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        let endpoint = connection.remote_id().to_string();
        // One request per stream, answered in turn until the phone hangs up.
        while let Ok((send, recv)) = connection.accept_bi().await {
            let _ = self.0.clone().serve(endpoint.clone(), send, recv).await;
        }
        Ok(())
    }
}

/// A chunk's file name: where it starts, and how long it is — so how much
/// of a photo has come is known without opening a sealed chunk.
fn chunk_name(offset: u64, len: u64) -> String {
    format!("{offset:016x}-{len:08x}")
}

fn parse_chunk(name: &str) -> Option<(u64, u64)> {
    let (offset, len) = name.split_once('-')?;
    Some((
        u64::from_str_radix(offset, 16).ok()?,
        u64::from_str_radix(len, 16).ok()?,
    ))
}

/// The chunks that have come, in order and without a gap; any after a gap
/// are dropped.
fn chunks(dir: &Path) -> std::io::Result<Vec<(u64, u64, PathBuf)>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut found: Vec<(u64, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            parse_chunk(&name).map(|(o, l)| (o, l, e.path()))
        })
        .collect();
    found.sort_by_key(|(offset, _, _)| *offset);
    let mut expected = 0;
    let mut kept = Vec::new();
    for (offset, len, path) in found {
        if offset == expected && len > 0 {
            expected += len;
            kept.push((offset, len, path));
        } else {
            std::fs::remove_file(&path)?;
        }
    }
    Ok(kept)
}

/// How much of a photo has come.
fn received(dir: &Path) -> std::io::Result<u64> {
    Ok(chunks(dir)?.iter().map(|(_, len, _)| len).sum())
}

/// The photo, put together from its chunks.
fn assemble(dir: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for (_, len, path) in chunks(dir)? {
        let chunk = sealed::read(&path)?;
        if chunk.len() as u64 != len {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "a chunk is not the length its name says",
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn remove_dir(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// A phone's file name as the library keeps it: the last part of whatever
/// path came, nothing hidden or unprintable, not too long.
fn file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim().trim_start_matches('.').trim();
    if clean.is_empty() {
        return "photo".into();
    }
    if clean.chars().count() <= 120 {
        return clean.to_string();
    }
    match extension(clean) {
        Some(ext) => {
            let stem: String = clean.chars().take(110).collect();
            format!("{}.{ext}", stem.trim_end_matches('.'))
        }
        None => clean.chars().take(120).collect(),
    }
}

/// A name's extension, lower-cased, when it looks like one.
fn extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()
        && (1..=5).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric()))
    .then(|| ext.to_ascii_lowercase())
}

/// The folder a newly paired phone's photos go in: its name, made safe,
/// and the start of its key so two phones called the same are apart.
pub fn folder_for(name: &str, endpoint: &str) -> String {
    let mut slug = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "phone" } else { slug };
    let key: String = endpoint
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(6)
        .collect();
    format!("{slug}-{key}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phones_file_name_is_kept_safe() {
        assert_eq!(
            file_name("IMG_20240501_101010.jpg"),
            "IMG_20240501_101010.jpg"
        );
        assert_eq!(file_name("../../etc/passwd"), "passwd");
        assert_eq!(file_name("DCIM\\Camera\\PXL_1.HEIC"), "PXL_1.HEIC");
        assert_eq!(file_name(".hidden.jpg"), "hidden.jpg");
        assert_eq!(file_name("a\u{0}b.jpg"), "ab.jpg");
        assert_eq!(file_name("   "), "photo");
        let long = format!("{}.jpg", "x".repeat(300));
        let kept = file_name(&long);
        assert!(
            kept.ends_with(".jpg") && kept.chars().count() <= 120,
            "{kept}"
        );
        assert_eq!(extension("PXL_1.HEIC").as_deref(), Some("heic"));
        assert_eq!(extension("noext"), None);
        assert_eq!(extension(".jpg"), None);
    }

    #[test]
    fn a_phones_folder_says_which_phone() {
        assert_eq!(
            folder_for("Marlin's Pixel 9", "a1b2c3d4e5"),
            "marlin-s-pixel-9-a1b2c3"
        );
        assert_eq!(folder_for("  ", "ffeedd99"), "phone-ffeedd");
        assert_eq!(folder_for("../..", "abcdef12"), "phone-abcdef");
    }

    #[test]
    fn only_the_chunks_without_a_gap_count() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::write(d.join(chunk_name(0, 4)), b"abcd").unwrap();
        std::fs::write(d.join(chunk_name(4, 2)), b"ef").unwrap();
        std::fs::write(d.join(chunk_name(10, 2)), b"zz").unwrap();
        assert_eq!(received(d).unwrap(), 6);
        assert!(
            !d.join(chunk_name(10, 2)).exists(),
            "the chunk past the gap is dropped"
        );
        assert_eq!(assemble(d).unwrap(), b"abcdef");
        assert_eq!(received(&d.join("none")).unwrap(), 0);
    }
}
