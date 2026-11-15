//! Content receipts (spec §14.1): the hub's signed word that a file with
//! this content was in this library at this time.
//!
//! A receipt is local and proves nothing to a stranger on its own — the
//! hub signs with its own key and its own clock. What it gives is a fixed
//! point: the owner (or anyone the owner hands the hub's public key) can
//! later check that a file is byte for byte the one that was imported, and
//! that the record of when was not rewritten since. The signing itself
//! lives in `tessera-export`; this is the record and where it is kept.

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::hash::ContentHash;
use crate::model::{PhotoId, Timestamp};

/// What a receipt's signature is made over starts with this.
pub const RECEIPT_CONTEXT: &str = "tessera/receipt/1";

/// One photo's receipt.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Receipt {
    /// The file's BLAKE3 content hash, as hex.
    pub content_hash: String,
    /// When the library took the file in.
    pub received_at: Timestamp,
    /// The hub key that signed, as hex.
    pub hub: String,
    /// The Ed25519 signature over [`Receipt::message`], as hex.
    pub signature: String,
}

impl Receipt {
    /// The bytes a receipt for this content and time is signed over.
    pub fn message_for(content_hash: &str, received_at: Timestamp) -> Vec<u8> {
        format!("{RECEIPT_CONTEXT}\n{content_hash}\n{}", received_at.0).into_bytes()
    }

    /// The bytes this receipt's signature is over.
    pub fn message(&self) -> Vec<u8> {
        Self::message_for(&self.content_hash, self.received_at)
    }
}

/// A photo still owed a receipt.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Unreceipted {
    /// The photo.
    pub photo: PhotoId,
    /// Its content hash.
    pub content_hash: ContentHash,
    /// When it was imported — the time its receipt will carry.
    pub imported_at: Timestamp,
}

/// Where receipts are kept.
pub trait ReceiptStore {
    /// Photos with no receipt yet, oldest import first. Photos in a vault
    /// are receipted like any other: a receipt never leaves the library
    /// except in an export, and an export never carries a vaulted photo.
    fn photos_needing_receipt(&self, limit: usize) -> Result<Vec<Unreceipted>>;

    /// How many photos have no receipt yet.
    fn count_needing_receipt(&self) -> Result<u64>;

    /// Keep a photo's receipt. A photo has one; the first stands.
    fn put_receipt(&self, photo: PhotoId, receipt: &Receipt) -> Result<()>;

    /// A photo's receipt, if it has one.
    fn get_receipt(&self, photo: PhotoId) -> Result<Option<Receipt>>;

    /// Every receipt, in a fixed order (time received, then content hash) —
    /// the order the library's Merkle root is taken in.
    fn all_receipts(&self) -> Result<Vec<Receipt>>;
}
