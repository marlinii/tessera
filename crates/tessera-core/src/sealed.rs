//! Files the library makes, sealed at rest under the library key.
//!
//! A thumbnail is a small copy of a photo; a draft is a photo half made.
//! Both sit in the library's folder, beside a database that is encrypted —
//! so they are too: XChaCha20-Poly1305, a fresh random nonce per file,
//! under a key derived from the library's recovery words. A copy of the
//! folder, wherever it ends up, holds nothing anyone without the words can
//! look at; and the same words open every copy, from any day.
//!
//! What a file is called says nothing either: names are keyed hashes, so a
//! folder of thumbnails does not list which photos the library holds.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::{Error, Result};

/// What every sealed file starts with, so a file that is not one — a
/// thumbnail from before the library was encrypted — is told apart.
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

    /// Seal `bytes`, bound to `purpose` — a thumbnail cannot be passed off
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
}
