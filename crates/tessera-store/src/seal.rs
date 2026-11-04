//! Face templates sealed at rest (Design Law 7).
//!
//! A face template is the one thing in the library that is a biometric
//! identifier. Each is sealed — XChaCha20-Poly1305, a fresh random nonce
//! per template, bound to its photo — under a key the library never
//! writes to its own folder: the daemon keeps it in the system keychain.
//! A copy of the database, wherever it ends up (a backup, a sync folder,
//! a disk sold on), holds templates nobody can read; and turning faces off
//! destroys the key first, so every such copy is unreadable from then on.
//!
//! What is sealed is the template alone. Where a face is, whose it is and
//! what the owner said of it stay readable to the library — they are what
//! shares by person, the People screen and carrying people across a new
//! detector work from — and no template is needed for any of it. Only the
//! face pass needs templates, to tell people apart, so only the face pass
//! needs the key.
//!
//! Once a library's templates are sealed it stays so: with no key loaded,
//! a template can be neither written nor read, never quietly kept in the
//! clear.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use tessera_core::{Error, Result};

/// Set once the library's templates are sealed (see the module docs).
pub(crate) const SEALED: &str = "faces_sealed";

/// The name the library's face key goes by in the keychain: random, so it
/// says nothing about the library or its owner.
pub(crate) const KEY_ID: &str = "faces_key_id";

/// What every sealed template starts with, so a blob that is not one is
/// refused rather than misread.
const MAGIC: &[u8; 4] = b"TFS1";
const NONCE: usize = 24;

/// The key face templates are sealed under: 256 random bits, wiped from
/// memory when dropped, never printed.
pub struct FaceKey(Zeroizing<[u8; 32]>);

impl FaceKey {
    /// A new key from the operating system's random source.
    pub fn generate() -> Result<Self> {
        let mut key = Zeroizing::new([0u8; 32]);
        getrandom::fill(key.as_mut())
            .map_err(|e| Error::InvalidData(format!("no randomness for a face key: {e}")))?;
        Ok(FaceKey(key))
    }

    /// A key as [`FaceKey::to_hex`] wrote it.
    pub fn from_hex(hex: &str) -> Result<Self> {
        let hex = hex.trim();
        let bad = || Error::InvalidData("a face key is 64 hex digits".into());
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(bad());
        }
        let mut key = Zeroizing::new([0u8; 32]);
        for (i, byte) in key.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| bad())?;
        }
        Ok(FaceKey(key))
    }

    /// The key as hex, for the keychain to keep. Wiped when dropped.
    pub fn to_hex(&self) -> Zeroizing<String> {
        let mut out = Zeroizing::new(String::with_capacity(64));
        for b in self.0.iter() {
            out.push_str(&format!("{b:02x}"));
        }
        out
    }
}

impl std::fmt::Debug for FaceKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FaceKey(…)")
    }
}

/// What a sealed template is bound to: its purpose and its photo, so a
/// template cannot be moved onto another photo unnoticed.
fn aad(photo: i64) -> Vec<u8> {
    let mut aad = b"tessera face template v1 / photo ".to_vec();
    aad.extend_from_slice(&photo.to_le_bytes());
    aad
}

fn cipher(key: &FaceKey) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(Key::from_slice(key.0.as_ref()))
}

/// Seal one template of `photo`.
pub(crate) fn seal(key: &FaceKey, photo: i64, plain: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; NONCE];
    getrandom::fill(&mut nonce)
        .map_err(|e| Error::InvalidData(format!("no randomness for a nonce: {e}")))?;
    let sealed = cipher(key)
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plain,
                aad: &aad(photo),
            },
        )
        .map_err(|_| Error::InvalidData("a face template could not be sealed".into()))?;
    let mut out = Vec::with_capacity(MAGIC.len() + NONCE + sealed.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// Open one sealed template of `photo`. Fails — never guesses — when the
/// key is not the one it was sealed under, or the blob is not a template.
pub(crate) fn open(key: &FaceKey, photo: i64, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
    let refused =
        || Error::InvalidData("this face key does not open the library's templates".into());
    let Some(rest) = blob.strip_prefix(MAGIC.as_slice()) else {
        return Err(refused());
    };
    if rest.len() < NONCE {
        return Err(refused());
    }
    let (nonce, sealed) = rest.split_at(NONCE);
    cipher(key)
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: sealed,
                aad: &aad(photo),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| refused())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_opens_only_with_its_key_on_its_photo() {
        let key = FaceKey::generate().unwrap();
        let plain = [7u8; 512];
        let sealed = seal(&key, 3, &plain).unwrap();
        assert!(!sealed.windows(16).any(|w| w == &plain[..16]));
        assert_eq!(open(&key, 3, &sealed).unwrap().as_slice(), &plain);
        assert!(open(&key, 4, &sealed).is_err(), "moved onto another photo");
        assert!(open(&FaceKey::generate().unwrap(), 3, &sealed).is_err());
        assert!(open(&key, 3, &plain).is_err(), "not a sealed template");
        // Two seals of one template differ: nothing to compare across rows.
        assert_ne!(seal(&key, 3, &plain).unwrap(), sealed);
    }

    #[test]
    fn a_key_round_trips_as_hex_and_never_prints() {
        let key = FaceKey::generate().unwrap();
        let again = FaceKey::from_hex(&key.to_hex()).unwrap();
        assert_eq!(*key.0, *again.0);
        assert_eq!(format!("{key:?}"), "FaceKey(…)");
        assert!(FaceKey::from_hex("abc").is_err());
        assert!(FaceKey::from_hex(&"zz".repeat(32)).is_err());
    }
}
