//! Files the library makes, sealed at rest under the library key.
//!
//! A thumbnail is a small copy of a photo; a draft is a photo half made.
//! Both sit in the library's folder, beside a database that is encrypted,
//! so they are too: XChaCha20-Poly1305, a fresh random nonce per file,
//! under a key derived from the library's recovery words. A copy of the
//! folder, wherever it ends up, holds nothing anyone without the words can
//! look at; and the same words open every copy, from any day.
//!
//! What a file is called says nothing either: names are keyed hashes, so a
//! folder of thumbnails does not list which photos the library holds.
//!
//! ## The library's own folders
//!
//! Photos Tessera keeps itself (received from peers, kept offline, cut
//! from screenshots, drafts and committed edits) live in folders the
//! library names with [`seal_folder`]. Whatever is written there through
//! [`write`](fn@write) is sealed; whatever is read through [`read`] is opened, from
//! any of those folders or any other place: a file that is not sealed (the
//! owner's own photos, which Tessera never rewrites) comes back as it is.
//! So everything downstream (decoding, hashing, sharing, exports) reads
//! photos one way, and never has to know which kind it holds.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::{Error, Result};

/// What every sealed file starts with, so a file that is not one (a
/// thumbnail from before the library was encrypted) is told apart.
const MAGIC: &[u8; 4] = b"TFL1";
const NONCE: usize = 24;

/// The key the library's own files are sealed under.
pub struct FileKey {
    seal: Zeroizing<[u8; 32]>,
    names: Zeroizing<[u8; 32]>,
}

impl FileKey {
    /// From key material the library key derived for files.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        let bytes = Zeroizing::new(bytes);
        FileKey {
            seal: Zeroizing::new(blake3::derive_key("tessera sealed file v1", bytes.as_ref())),
            names: Zeroizing::new(blake3::derive_key("tessera file name v1", bytes.as_ref())),
        }
    }

    /// Seal `bytes`, bound to `purpose`: a thumbnail cannot be passed off
    /// as a draft.
    pub fn seal(&self, purpose: &[u8], bytes: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0u8; NONCE];
        getrandom::fill(&mut nonce)
            .map_err(|e| Error::InvalidData(format!("no randomness to seal a file: {e}")))?;
        let cipher = XChaCha20Poly1305::new(Key::from_slice(self.seal.as_ref()));
        let sealed = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: bytes,
                    aad: purpose,
                },
            )
            .map_err(|_| Error::InvalidData("could not seal a file".into()))?;
        let mut out = Vec::with_capacity(MAGIC.len() + NONCE + sealed.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Open what [`FileKey::seal`] made for `purpose`.
    pub fn open(&self, purpose: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
        if !is_sealed(sealed) || sealed.len() < MAGIC.len() + NONCE {
            return Err(Error::InvalidData("not a sealed file".into()));
        }
        let (nonce, body) = sealed[MAGIC.len()..].split_at(NONCE);
        XChaCha20Poly1305::new(Key::from_slice(self.seal.as_ref()))
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: body,
                    aad: purpose,
                },
            )
            .map_err(|_| {
                Error::InvalidData("a sealed file this library's key does not open".into())
            })
    }

    /// What a file about `what` is called: the same for the same library,
    /// meaningless to anyone without its words.
    pub fn name(&self, what: &str) -> String {
        blake3::keyed_hash(&self.names, what.as_bytes()).to_hex()[..32].to_string()
    }
}

impl std::fmt::Debug for FileKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FileKey(…)")
    }
}

/// Whether `bytes` are a sealed file.
pub fn is_sealed(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// What a file in the library's own folders is sealed for: one purpose for
/// them all, so a file keeps opening when it is moved between them.
const LIBRARY_FILE: &[u8] = b"library file";

/// The folders whose files are sealed, each with its library's key.
static FOLDERS: RwLock<Vec<(PathBuf, Arc<FileKey>)>> = RwLock::new(Vec::new());

/// From now on, seal what is written under `dir` through [`write`](fn@write) with
/// `key`, and open it again through [`read`]. A library that is not
/// encrypted names none, and its files are written as they are.
pub fn seal_folder(dir: &Path, key: Arc<FileKey>) {
    let mut folders = FOLDERS.write().unwrap_or_else(|e| e.into_inner());
    if !folders.iter().any(|(d, _)| d == dir) {
        folders.push((dir.to_path_buf(), key));
    }
}

/// The key of the folder `path` is in, if it is in a sealed one.
fn key_for(path: &Path) -> Option<Arc<FileKey>> {
    let folders = FOLDERS.read().unwrap_or_else(|e| e.into_inner());
    folders
        .iter()
        .filter(|(dir, _)| path.starts_with(dir))
        .max_by_key(|(dir, _)| dir.components().count())
        .map(|(_, key)| key.clone())
}

/// Whether what is written at `path` is sealed.
pub fn is_sealed_folder(path: &Path) -> bool {
    key_for(path).is_some()
}

/// What to call a file about `what` in `dir`: a keyed name when the folder
/// is sealed (saying nothing of what the file is or where it came from),
/// and `None` when it is not, for the caller's own readable name.
pub fn name_in(dir: &Path, what: &str) -> Option<String> {
    key_for(dir).map(|key| key.name(what))
}

/// Read a file, opening it if it is sealed. A sealed file opens under the
/// key of the folder it is in, or else under any library key this process
/// holds (one moved out of its folder still opens).
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let bytes = std::fs::read(path)?;
    if !is_sealed(&bytes) {
        return Ok(bytes);
    }
    if let Some(key) = key_for(path) {
        if let Ok(open) = key.open(LIBRARY_FILE, &bytes) {
            return Ok(open);
        }
    }
    let keys: Vec<Arc<FileKey>> = FOLDERS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(_, key)| key.clone())
        .collect();
    keys.iter()
        .find_map(|key| key.open(LIBRARY_FILE, &bytes).ok())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} is sealed under a library key that is not here",
                    path.display()
                ),
            )
        })
}

/// Write a file whole or not at all (beside its place, then renamed in)
/// readable by the owner's account only, and sealed when it is in a sealed
/// folder.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let sealed;
    let body = match key_for(path) {
        Some(key) => {
            sealed = key
                .seal(LIBRARY_FILE, bytes)
                .map_err(|e| io::Error::other(e.to_string()))?;
            &sealed[..]
        }
        None => bytes,
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let temp = path.with_file_name(format!(
        ".{}.{}-{}.partial",
        name.unwrap_or_default(),
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let written = write_private(&temp, body).and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Seal, in place, a file in a sealed folder that was written before the
/// library was encrypted. The sealed copy replaces it whole, and only then
/// are the plain bytes overwritten (through a handle opened before), so a
/// stop at any moment leaves the photo, plain or sealed, never neither.
/// `false` when there was nothing to do.
pub fn seal_in_place(path: &Path) -> io::Result<bool> {
    if key_for(path).is_none() {
        return Ok(false);
    }
    let bytes = std::fs::read(path)?;
    if is_sealed(&bytes) {
        return Ok(false);
    }
    let plain = std::fs::OpenOptions::new().write(true).open(path)?;
    write(path, &bytes)?;
    overwrite(plain, bytes.len())?;
    Ok(true)
}

/// Overwrite a file's bytes, then remove it: what it held is not left
/// readable in the space it took (on a disk that writes in place: see
/// `docs/security.md`).
pub fn shred(path: &Path) -> io::Result<()> {
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    let len = file.metadata()?.len();
    overwrite(file, len as usize)?;
    std::fs::remove_file(path)
}

fn overwrite(mut file: std::fs::File, len: usize) -> io::Result<()> {
    use std::io::{Seek, Write};
    file.seek(io::SeekFrom::Start(0))?;
    let zeros = vec![0u8; len.clamp(1, 1 << 20)];
    let mut left = len;
    while left > 0 {
        let n = left.min(zeros.len());
        file.write_all(&zeros[..n])?;
        left -= n;
    }
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_file_opens_only_with_its_key_and_purpose() {
        let key = FileKey::from_bytes([7; 32]);
        let sealed = key.seal(b"thumb", b"pixels").unwrap();
        assert!(is_sealed(&sealed));
        assert!(!sealed.windows(6).any(|w| w == b"pixels"));
        assert_eq!(key.open(b"thumb", &sealed).unwrap(), b"pixels");
        assert!(key.open(b"draft", &sealed).is_err());
        assert!(FileKey::from_bytes([8; 32])
            .open(b"thumb", &sealed)
            .is_err());
        assert_eq!(key.name("abc"), FileKey::from_bytes([7; 32]).name("abc"));
        assert_ne!(key.name("abc"), FileKey::from_bytes([8; 32]).name("abc"));
        assert!(!key.name("abc").contains("abc"));
    }
    #[test]
    fn a_sealed_folder_seals_what_is_written_and_reads_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let sealed_dir = dir.path().join("received");
        let plain_dir = dir.path().join("owner");
        seal_folder(&sealed_dir, Arc::new(FileKey::from_bytes([9; 32])));

        let photo = sealed_dir.join("peer-1").join("a.jpg");
        write(&photo, b"the pixels").unwrap();
        let on_disk = std::fs::read(&photo).unwrap();
        assert!(is_sealed(&on_disk));
        assert!(!on_disk.windows(6).any(|w| w == b"pixels"));
        assert_eq!(read(&photo).unwrap(), b"the pixels");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&photo).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        // Moved out of its folder, it still opens.
        let moved = dir.path().join("moved.jpg");
        std::fs::rename(&photo, &moved).unwrap();
        assert_eq!(read(&moved).unwrap(), b"the pixels");

        // Outside a sealed folder, files are what they are.
        let own = plain_dir.join("b.jpg");
        write(&own, b"the owner's").unwrap();
        assert_eq!(std::fs::read(&own).unwrap(), b"the owner's");
        assert_eq!(read(&own).unwrap(), b"the owner's");
        assert!(name_in(&plain_dir, "x").is_none());
        let name = name_in(&sealed_dir.join("peer-1"), "received abc").unwrap();
        assert!(!name.contains("abc"));

        // A file from before is sealed where it lies.
        let before = sealed_dir.join("before.jpg");
        std::fs::write(&before, b"older pixels").unwrap();
        assert!(seal_in_place(&before).unwrap());
        assert!(is_sealed(&std::fs::read(&before).unwrap()));
        assert_eq!(read(&before).unwrap(), b"older pixels");
        assert!(!seal_in_place(&before).unwrap());

        shred(&before).unwrap();
        assert!(!before.exists());
    }

    #[test]
    fn a_sealed_file_without_its_key_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let stranger = FileKey::from_bytes([3; 32]);
        let path = dir.path().join("x.jpg");
        std::fs::write(&path, stranger.seal(LIBRARY_FILE, b"pixels").unwrap()).unwrap();
        let err = read(&path).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
