//! Signing with the hub's key: receipts, manifests, and the one number
//! that stands for every receipt at once.

use ed25519_dalek::{Signature, Signer as _, SigningKey, Verifier as _, VerifyingKey};
use tessera_core::{ContentHash, Receipt, Timestamp};

/// The hub's key, for signing. Ed25519 — the same key peers know the hub
/// by, so what it signs can be checked by anyone it has paired with.
pub struct Signer(SigningKey);

impl Signer {
    /// From the hub key's 32 secret bytes.
    pub fn from_bytes(secret: &[u8; 32]) -> Self {
        Self(SigningKey::from_bytes(secret))
    }

    /// The public half, as hex — what a signature is checked against.
    pub fn public_hex(&self) -> String {
        to_hex(&self.0.verifying_key().to_bytes())
    }

    /// Sign `message`; the signature as hex.
    pub fn sign_hex(&self, message: &[u8]) -> String {
        to_hex(&self.0.sign(message).to_bytes())
    }

    /// A receipt: this hub's word that content with this hash was taken
    /// into the library at `received_at`.
    pub fn receipt(&self, content_hash: &ContentHash, received_at: Timestamp) -> Receipt {
        let content_hash = content_hash.to_hex();
        let signature = self.sign_hex(&Receipt::message_for(&content_hash, received_at));
        Receipt {
            content_hash,
            received_at,
            hub: self.public_hex(),
            signature,
        }
    }
}

/// Whether `signature_hex` is `public_hex`'s signature over `message`.
/// Anything malformed is simply not a signature.
pub fn verify(public_hex: &str, message: &[u8], signature_hex: &str) -> bool {
    let (Some(key), Some(sig)) = (from_hex::<32>(public_hex), from_hex::<64>(signature_hex)) else {
        return false;
    };
    let Ok(key) = VerifyingKey::from_bytes(&key) else {
        return false;
    };
    key.verify(message, &Signature::from_bytes(&sig)).is_ok()
}

/// Whether a receipt's signature is its hub's over its own content.
pub fn verify_receipt(receipt: &Receipt) -> bool {
    verify(&receipt.hub, &receipt.message(), &receipt.signature)
}

/// One hash standing for every receipt given, in the order given — a
/// Merkle root (BLAKE3; leaves and inner nodes hashed apart, an odd node
/// carried up). Publishing it anywhere fixes all of them in time without
/// saying a word about any photo. `None` for no receipts.
pub fn merkle_root(receipts: &[Receipt]) -> Option<String> {
    let mut level: Vec<[u8; 32]> = receipts
        .iter()
        .map(|r| {
            let mut h = blake3::Hasher::new();
            h.update(&[0]);
            h.update(&r.message());
            h.update(b"\n");
            h.update(r.signature.as_bytes());
            *h.finalize().as_bytes()
        })
        .collect();
    if level.is_empty() {
        return None;
    }
    while level.len() > 1 {
        level = level
            .chunks(2)
            .map(|pair| match pair {
                [a, b] => {
                    let mut h = blake3::Hasher::new();
                    h.update(&[1]);
                    h.update(a);
                    h.update(b);
                    *h.finalize().as_bytes()
                }
                [a] => *a,
                _ => unreachable!("chunks of two"),
            })
            .collect();
    }
    Some(to_hex(&level[0]))
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex<const N: usize>(hex: &str) -> Option<[u8; N]> {
    let hex = hex.trim();
    if hex.len() != 2 * N || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signer(seed: u8) -> Signer {
        Signer::from_bytes(&[seed; 32])
    }

    #[test]
    fn a_receipt_holds_for_its_content_and_time_and_nothing_else() {
        let hash = ContentHash::from_bytes([7; 32]);
        let receipt = signer(1).receipt(&hash, Timestamp(1_700_000_000_000));
        assert!(verify_receipt(&receipt));

        let mut later = receipt.clone();
        later.received_at = Timestamp(1_700_000_000_001);
        assert!(!verify_receipt(&later), "the time is signed");

        let mut other = receipt.clone();
        other.content_hash = ContentHash::from_bytes([8; 32]).to_hex();
        assert!(!verify_receipt(&other), "the content is signed");

        let mut theirs = receipt.clone();
        theirs.hub = signer(2).public_hex();
        assert!(!verify_receipt(&theirs), "by this hub, not another");

        let mut broken = receipt;
        broken.signature = "not hex".into();
        assert!(!verify_receipt(&broken));
    }

    #[test]
    fn the_root_changes_with_any_receipt_and_with_their_order() {
        let s = signer(3);
        let r: Vec<Receipt> = (0..5u8)
            .map(|i| s.receipt(&ContentHash::from_bytes([i; 32]), Timestamp(i64::from(i))))
            .collect();
        assert_eq!(merkle_root(&[]), None);
        let root = merkle_root(&r).unwrap();
        assert_eq!(root.len(), 64);
        assert_eq!(
            merkle_root(&r).unwrap(),
            root,
            "the same receipts, the same root"
        );
        assert_ne!(merkle_root(&r[..4]).unwrap(), root);
        let mut swapped = r.clone();
        swapped.swap(0, 1);
        assert_ne!(merkle_root(&swapped).unwrap(), root);
        // One receipt's root is not its bare leaf dressed as a node of two.
        assert_ne!(
            merkle_root(&r[..1]),
            merkle_root(&[r[0].clone(), r[0].clone()])
        );
    }
}
