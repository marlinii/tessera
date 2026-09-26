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

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ShareError;

/// The protocol's ALPN. Bumped when a frame changes shape.
pub const ALPN: &[u8] = b"tessera/share/1";

/// The largest header either side will read. A header is a request or a
/// photo list; ten thousand photos of metadata fit comfortably.
pub const MAX_HEADER: usize = 16 * 1024 * 1024;

/// The largest body either side will read: one photo, original resolution.
pub const MAX_BODY: u64 = 256 * 1024 * 1024;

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
    let header = serde_json::to_vec(header).map_err(|e| ShareError::Invalid(e.to_string()))?;
    let mut out = Vec::with_capacity(12 + header.len());
    out.extend_from_slice(&(header.len() as u32).to_be_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&(body.len() as u64).to_be_bytes());
    send.write_all(&out).await.map_err(ShareError::transport)?;
    send.write_all(body).await.map_err(ShareError::transport)?;
    send.finish().map_err(ShareError::transport)?;
    Ok(())
}

/// Read one frame, refusing anything over the limits before allocating it.
pub async fn read_frame(
    recv: &mut iroh::endpoint::RecvStream,
    max_body: u64,
) -> Result<(Value, Vec<u8>), ShareError> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len)
        .await
        .map_err(ShareError::transport)?;
    let header_len = u32::from_be_bytes(len) as usize;
    if header_len > MAX_HEADER {
        return Err(ShareError::Invalid(format!("header of {header_len} bytes")));
    }
    let mut header = vec![0u8; header_len];
    recv.read_exact(&mut header)
        .await
        .map_err(ShareError::transport)?;
    let mut len = [0u8; 8];
    recv.read_exact(&mut len)
        .await
        .map_err(ShareError::transport)?;
    let body_len = u64::from_be_bytes(len);
    if body_len > max_body {
        return Err(ShareError::Invalid(format!(
            "a body of {body_len} bytes is over the {max_body}-byte limit"
        )));
    }
    let mut body = vec![0u8; body_len as usize];
    recv.read_exact(&mut body)
        .await
        .map_err(ShareError::transport)?;
    let header = serde_json::from_slice(&header).map_err(|e| ShareError::Invalid(e.to_string()))?;
    Ok((header, body))
}
