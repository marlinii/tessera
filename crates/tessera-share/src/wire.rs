//! What travels between hubs, and how it is framed.
//!
//! One request is one bidirectional QUIC stream: a frame goes each way and
//! the stream ends. A frame is a JSON header — small, inspectable, easy to
//! audit — followed by an optional run of raw bytes for the photo itself, so
//! a twelve-megapixel original is never base64'd into a JSON string.
//!
//! ```text
//! u32 BE header length | header (JSON) | u64 BE body length | body
//! ```
//!
//! The framing is the relay's (`tessera_relay::frame`); hubs speak it under
//! their own ALPN.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ShareError;

/// The protocol's ALPN. Bumped when a frame changes shape.
pub const ALPN: &[u8] = b"tessera/share/1";

pub use tessera_relay::frame::{MAX_BODY, MAX_HEADER};

/// Which rendition of a photo to fetch.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    /// The preview.
    Thumb,
    /// The original file, byte for byte.
    Full,
}

/// Everything a peer can ask.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Redeem an invite. The only request a key nobody has paired with may
    /// make.
    Pair {
        /// The invite's secret, hex.
        secret: String,
        /// What the redeeming hub calls itself.
        name: String,
        /// Where the redeeming hub can be reached, as a dialing hint.
        addr: Option<String>,
    },
    /// The shares granted to the asker.
    Shares,
    /// What one share holds.
    List {
        /// The share.
        share: i64,
    },
    /// One photo's bytes.
    Fetch {
        /// The share it is reached through.
        share: i64,
        /// The photo, by content hash — never by the owner's row id.
        photo: String,
        /// Preview or original.
        size: Size,
    },
    /// Add a photo; the body is the file.
    Contribute {
        /// The share to add it through.
        share: i64,
        /// The file's name on the contributor's side.
        filename: String,
    },
}

impl Request {
    /// A short name for the audit log.
    pub fn name(&self) -> &'static str {
        match self {
            Request::Pair { .. } => "pair",
            Request::Shares => "shares",
            Request::List { .. } => "list",
            Request::Fetch { .. } => "fetch",
            Request::Contribute { .. } => "contribute",
        }
    }

    /// The share it concerns, if it names one.
    pub fn share(&self) -> Option<i64> {
        match self {
            Request::List { share }
            | Request::Fetch { share, .. }
            | Request::Contribute { share, .. } => Some(*share),
            _ => None,
        }
    }
}

/// Write one frame and end the stream.
pub async fn write_frame(
    send: &mut iroh::endpoint::SendStream,
    header: &Value,
    body: &[u8],
) -> Result<(), ShareError> {
    Ok(tessera_relay::frame::write(send, header, body).await?)
}

/// Read one frame, refusing anything over the limits before allocating it.
pub async fn read_frame(
    recv: &mut iroh::endpoint::RecvStream,
    max_body: u64,
) -> Result<(Value, Vec<u8>), ShareError> {
    Ok(tessera_relay::frame::read(recv, max_body).await?)
}
