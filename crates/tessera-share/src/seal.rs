//! Encryption for sharing through a relay (spec §9.3).
//!
//! iroh already encrypts every connection end to end. This module is for
//! what has to wait somewhere while one side is offline: a relay's mailbox
//! holds it, and the relay must learn nothing from holding it.
//!
//! Two constructions, both XChaCha20-Poly1305:
//!
//! - **Sealed to a hub** ([`seal_to`] / [`open_from`]): an ephemeral X25519
//!   key agreement with the recipient's hub key, and an Ed25519 signature by
//!   the sender's hub key inside. Only the recipient can read it, and the
//!   recipient knows which pinned key wrote it — a relay can neither read nor
//!   forge one. Manifests and contributions travel this way, and so do the
//!   collection keys, inside the manifests.
//! - **Under a collection key** ([`CollectionKey::seal`]): a random 32-byte
//!   key per collection (one scope's photos) and epoch, for the photos themselves, so one
//!   preview is stored once on the relay however many peers may see it.
//!
//! A hub key is Ed25519. Its X25519 form is the standard birational map, so
//! a hub has one identity for signing, for the transport and for this
//! (spec §3: one transport, one identity). Every ciphertext is bound to what
//! it is for by its associated data, so a sealed thing cannot be replayed as
//! a different thing.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use curve25519_dalek::MontgomeryPoint;
use iroh::{PublicKey, SecretKey, Signature};

use crate::ShareError;

/// The first byte of everything this module writes. Bumped when a
/// construction changes.
const VERSION: u8 = 1;

/// The key-derivation context for sealed boxes.
const SEAL_KDF: &str = "tessera 2026-09 seal-to-hub v1";

const NONCE: usize = 24;
const TAG: usize = 16;
const POINT: usize = 32;
const SIGNATURE: usize = 64;

fn random<const N: usize>() -> Result<[u8; N], ShareError> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|e| ShareError::Invalid(format!("no randomness: {e}")))?;
    Ok(out)
}

fn cipher(key: &[u8; 32]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.into())
}

/// One answer for every failure to open: a tampered, truncated, misaddressed
/// or forged ciphertext are all the same thing to whoever holds it.
fn unreadable() -> ShareError {
    ShareError::Invalid("that could not be opened".into())
}

/// `nonce || ciphertext`, under `key`, bound to `aad`.
fn encrypt(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, ShareError> {
    let nonce: [u8; NONCE] = random()?;
    let sealed = cipher(key)
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| ShareError::Invalid("encryption failed".into()))?;
    let mut out = Vec::with_capacity(NONCE + sealed.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

fn decrypt(key: &[u8; 32], aad: &[u8], data: &[u8]) -> Result<Vec<u8>, ShareError> {
    if data.len() < NONCE + TAG {
        return Err(unreadable());
    }
    let (nonce, sealed) = data.split_at(NONCE);
    cipher(key)
        .decrypt(XNonce::from_slice(nonce), Payload { msg: sealed, aad })
        .map_err(|_| unreadable())
}

/// A hub's public key as an X25519 point.
fn x25519_public(key: &PublicKey) -> MontgomeryPoint {
    key.as_verifying_key().to_montgomery()
}

/// A hub's secret key as X25519 scalar bytes (clamped when used).
fn x25519_secret(key: &SecretKey) -> [u8; 32] {
    key.as_signing_key().to_scalar_bytes()
}

/// The box key for one ephemeral agreement. Both public halves go in, so a
/// box is bound to the exact pair it was made between.
fn box_key(shared: &MontgomeryPoint, ephemeral: &[u8; 32], recipient: &[u8; 32]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_derive_key(SEAL_KDF);
    hasher.update(shared.as_bytes());
    hasher.update(ephemeral);
    hasher.update(recipient);
    *hasher.finalize().as_bytes()
}

/// The bytes a sender signs: what the box is for, who it is to, and what it
/// says. Signing the recipient stops a box being re-sealed to someone else
/// and passed off as having been written to them.
fn signed_bytes(context: &[u8], recipient: &PublicKey, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + context.len() + 32 + body.len());
    out.extend_from_slice(&(context.len() as u64).to_be_bytes());
    out.extend_from_slice(context);
    out.extend_from_slice(recipient.as_bytes());
    out.extend_from_slice(body);
    out
}

/// Seal `body` to `recipient`, signed by `sender`, for `context`.
///
/// ```text
/// version | ephemeral X25519 public (32) | nonce (24) | ciphertext of (signature (64) | body) | tag (16)
/// ```
pub fn seal_to(
    sender: &SecretKey,
    recipient: &PublicKey,
    context: &[u8],
    body: &[u8],
) -> Result<Vec<u8>, ShareError> {
    let ephemeral_secret: [u8; 32] = random()?;
    let ephemeral = MontgomeryPoint::mul_base_clamped(ephemeral_secret);
    let them = x25519_public(recipient);
    let shared = them.mul_clamped(ephemeral_secret);
    let key = box_key(&shared, ephemeral.as_bytes(), them.as_bytes());

    let signature = sender.sign(&signed_bytes(context, recipient, body));
    let mut inner = Vec::with_capacity(SIGNATURE + body.len());
    inner.extend_from_slice(&signature.to_bytes());
    inner.extend_from_slice(body);

    let mut out = Vec::with_capacity(1 + POINT + NONCE + inner.len() + TAG);
    out.push(VERSION);
    out.extend_from_slice(ephemeral.as_bytes());
    out.extend_from_slice(&encrypt(&key, context, &inner)?);
    Ok(out)
}

/// Open a box sealed to `me` for `context`, and check that `sender` wrote it.
///
/// A box for someone else, for another context, from another sender, or
/// altered on the way all fail the same way.
pub fn open_from(
    me: &SecretKey,
    sender: &PublicKey,
    context: &[u8],
    data: &[u8],
) -> Result<Vec<u8>, ShareError> {
    if data.len() < 1 + POINT || data[0] != VERSION {
        return Err(unreadable());
    }
    let ephemeral: [u8; 32] = data[1..1 + POINT].try_into().expect("32 bytes");
    let shared = MontgomeryPoint(ephemeral).mul_clamped(x25519_secret(me));
    // A low-order point makes the agreement all zeros, whatever our key:
    // nothing honest sends one.
    if shared.as_bytes() == &[0u8; 32] {
        return Err(unreadable());
    }
    let mine = x25519_public(&me.public());
    let key = box_key(&shared, &ephemeral, mine.as_bytes());
    let inner = decrypt(&key, context, &data[1 + POINT..])?;
    if inner.len() < SIGNATURE {
        return Err(unreadable());
    }
    let (signature, body) = inner.split_at(SIGNATURE);
    let signature = Signature::from_bytes(signature.try_into().expect("64 bytes"));
    sender
        .verify(&signed_bytes(context, &me.public(), body), &signature)
        .map_err(|_| unreadable())?;
    Ok(body.to_vec())
}

/// The key one collection's photos are sealed under, for one epoch.
///
/// Whoever holds it can read every photo sealed under it, so it is only ever
/// handed out inside a box sealed to a peer the owner's policy allows, and a
/// new one is made whenever someone who held one should stop being able to
/// read what comes next (spec §9.3: rotate on revocation).
#[derive(Clone, PartialEq, Eq)]
pub struct CollectionKey([u8; 32]);

impl std::fmt::Debug for CollectionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CollectionKey(..)")
    }
}

impl CollectionKey {
    /// A new random key.
    pub fn generate() -> Result<Self, ShareError> {
        Ok(CollectionKey(random()?))
    }

    /// From stored bytes.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        CollectionKey(bytes)
    }

    /// From stored bytes of unknown length.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, ShareError> {
        let bytes: [u8; 32] = bytes
            .try_into()
            .map_err(|_| ShareError::Invalid("a collection key is 32 bytes".into()))?;
        Ok(CollectionKey(bytes))
    }

    /// The bytes, for storing and for carrying inside a sealed box.
    pub fn to_bytes(&self) -> [u8; 32] {
        self.0
    }

    /// Seal `plaintext` under this key, bound to `aad`.
    pub fn seal(&self, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, ShareError> {
        let mut out = vec![VERSION];
        out.extend_from_slice(&encrypt(&self.0, aad, plaintext)?);
        Ok(out)
    }

    /// Open what [`CollectionKey::seal`] made with the same `aad`.
    pub fn open(&self, aad: &[u8], data: &[u8]) -> Result<Vec<u8>, ShareError> {
        match data.split_first() {
            Some((&VERSION, rest)) => decrypt(&self.0, aad, rest),
            _ => Err(unreadable()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_box_opens_for_its_recipient_only() {
        let owner = SecretKey::generate();
        let peer = SecretKey::generate();
        let other = SecretKey::generate();
        let sealed = seal_to(&owner, &peer.public(), b"manifest", b"hello").unwrap();

        assert_eq!(
            open_from(&peer, &owner.public(), b"manifest", &sealed).unwrap(),
            b"hello"
        );
        // Someone else's key, the wrong sender, the wrong purpose: no.
        assert!(open_from(&other, &owner.public(), b"manifest", &sealed).is_err());
        assert!(open_from(&peer, &other.public(), b"manifest", &sealed).is_err());
        assert!(open_from(&peer, &owner.public(), b"contribution", &sealed).is_err());
        // Two seals of the same thing look nothing alike.
        let again = seal_to(&owner, &peer.public(), b"manifest", b"hello").unwrap();
        assert_ne!(sealed, again);
    }

    #[test]
    fn every_altered_byte_is_caught() {
        let owner = SecretKey::generate();
        let peer = SecretKey::generate();
        let sealed = seal_to(&owner, &peer.public(), b"m", b"some body").unwrap();
        for i in 0..sealed.len() {
            let mut bad = sealed.clone();
            bad[i] ^= 0x01;
            assert!(
                open_from(&peer, &owner.public(), b"m", &bad).is_err(),
                "byte {i}"
            );
        }
        assert!(open_from(&peer, &owner.public(), b"m", &sealed[..sealed.len() - 1]).is_err());
        assert!(open_from(&peer, &owner.public(), b"m", &[]).is_err());
    }

    #[test]
    fn a_relay_cannot_forge_a_box_from_the_owner() {
        // Anyone can encrypt to the peer's public key — that is what makes it
        // a public key. What they cannot do is sign as the owner.
        let owner = SecretKey::generate();
        let peer = SecretKey::generate();
        let relay = SecretKey::generate();
        let forged = seal_to(&relay, &peer.public(), b"m", b"trust me").unwrap();
        assert!(open_from(&peer, &owner.public(), b"m", &forged).is_err());
    }

    #[test]
    fn a_low_order_point_is_refused() {
        let peer = SecretKey::generate();
        let mut evil = vec![VERSION];
        evil.extend_from_slice(&[0u8; 32]); // the identity: agreement is all zeros
        evil.extend_from_slice(&[0u8; NONCE + TAG + SIGNATURE]);
        assert!(open_from(&peer, &peer.public(), b"m", &evil).is_err());
    }

    #[test]
    fn a_collection_key_binds_what_it_sealed_to_its_purpose() {
        let key = CollectionKey::generate().unwrap();
        let sealed = key.seal(b"photo abc thumb", b"pixels").unwrap();
        assert_eq!(key.open(b"photo abc thumb", &sealed).unwrap(), b"pixels");
        // The same ciphertext presented as a different photo is refused.
        assert!(key.open(b"photo def thumb", &sealed).is_err());
        assert!(CollectionKey::generate()
            .unwrap()
            .open(b"photo abc thumb", &sealed)
            .is_err());
        let round = CollectionKey::from_slice(&key.to_bytes()).unwrap();
        assert_eq!(round, key);
        assert_eq!(format!("{key:?}"), "CollectionKey(..)");
    }
}
