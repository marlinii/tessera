//! Content and perceptual hashes — the identity and near-duplicate primitives.

use std::fmt::{self, Write as _};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// A BLAKE3 content hash (32 bytes): the exact-dedup and provenance identity of a
/// file. Computed at ingest by `tessera-index` (Phase 1, Sprint 2).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    /// Length of a content hash in bytes.
    pub const LEN: usize = 32;

    /// Build a hash from its raw 32 bytes.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The raw 32 bytes.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The raw bytes as a slice (convenient for binding as a SQL blob).
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    /// Lowercase hex encoding (64 chars).
    pub fn to_hex(&self) -> String {
        let mut s = String::with_capacity(Self::LEN * 2);
        for b in self.0 {
            let _ = write!(s, "{b:02x}");
        }
        s
    }

    /// Parse a lowercase/uppercase hex string of exactly 64 characters.
    pub fn from_hex(hex: &str) -> Result<Self> {
        if hex.len() != Self::LEN * 2 {
            return Err(Error::InvalidData(format!(
                "content hash must be {} hex chars, got {}",
                Self::LEN * 2,
                hex.len()
            )));
        }
        let mut out = [0u8; 32];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
                .map_err(|e| Error::InvalidData(format!("invalid hex: {e}")))?;
        }
        Ok(Self(out))
    }

    /// Build a hash from a byte slice that must be exactly 32 bytes long.
    pub fn from_slice(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; 32] = bytes.try_into().map_err(|_| {
            Error::InvalidData(format!(
                "content hash must be 32 bytes, got {}",
                bytes.len()
            ))
        })?;
        Ok(Self(arr))
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentHash({})", self.to_hex())
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// A 64-bit perceptual hash for near-duplicate detection via Hamming distance.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Phash(pub u64);

impl Phash {
    /// The number of differing bits between two perceptual hashes.
    pub fn hamming_distance(self, other: Phash) -> u32 {
        (self.0 ^ other.0).count_ones()
    }

    /// Reinterpret the 64 bits as `i64` for storage in SQLite (which has no `u64`).
    pub fn to_i64(self) -> i64 {
        self.0 as i64
    }

    /// Recover a [`Phash`] from its `i64` storage representation.
    pub fn from_i64(v: i64) -> Self {
        Phash(v as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_hash_hex_roundtrip() {
        let h = ContentHash::from_bytes([0xAB; 32]);
        let hex = h.to_hex();
        assert_eq!(hex.len(), 64);
        assert_eq!(ContentHash::from_hex(&hex).unwrap(), h);
        assert!(ContentHash::from_hex("xyz").is_err());
        assert!(ContentHash::from_hex(&"zz".repeat(32)).is_err());
    }

    #[test]
    fn phash_hamming_and_roundtrip() {
        assert_eq!(Phash(0).hamming_distance(Phash(0)), 0);
        assert_eq!(Phash(0).hamming_distance(Phash(0xF)), 4);
        assert_eq!(Phash(0b1010).hamming_distance(Phash(0b0101)), 4);
        let p = Phash(0xDEAD_BEEF_0000_1111);
        assert_eq!(Phash::from_i64(p.to_i64()), p);
    }
}
