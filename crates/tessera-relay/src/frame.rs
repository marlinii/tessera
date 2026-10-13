//! How one request and its reply travel on a stream.
//!
//! One request is one bidirectional QUIC stream: a frame goes each way and
//! the stream ends. A frame is a JSON header — small, inspectable — followed
//! by an optional run of raw bytes, so a photo is never base64'd into JSON.
//!
//! ```text
//! u32 BE header length | header (JSON) | u64 BE body length | body
//! ```
//!
//! Hubs talking to each other use the same framing under their own ALPN.

use iroh::endpoint::{RecvStream, SendStream};
use serde_json::Value;

use crate::RelayError;

/// The largest header either side will read.
pub const MAX_HEADER: usize = 16 * 1024 * 1024;

/// The largest body either side will read: one photo, original resolution,
/// sealed.
pub const MAX_BODY: u64 = 256 * 1024 * 1024;

/// Write one frame and end the stream.
pub async fn write(send: &mut SendStream, header: &Value, body: &[u8]) -> Result<(), RelayError> {
    let header = serde_json::to_vec(header).map_err(|e| RelayError::Invalid(e.to_string()))?;
    let mut out = Vec::with_capacity(12 + header.len());
    out.extend_from_slice(&(header.len() as u32).to_be_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&(body.len() as u64).to_be_bytes());
    send.write_all(&out).await.map_err(RelayError::transport)?;
    send.write_all(body).await.map_err(RelayError::transport)?;
    send.finish().map_err(RelayError::transport)?;
    Ok(())
}

/// Read one frame, refusing anything over the limits before allocating it.
pub async fn read(recv: &mut RecvStream, max_body: u64) -> Result<(Value, Vec<u8>), RelayError> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len)
        .await
        .map_err(RelayError::transport)?;
    let header_len = u32::from_be_bytes(len) as usize;
    if header_len > MAX_HEADER {
        return Err(RelayError::Invalid(format!("header of {header_len} bytes")));
    }
    let mut header = vec![0u8; header_len];
    recv.read_exact(&mut header)
        .await
        .map_err(RelayError::transport)?;
    let mut len = [0u8; 8];
    recv.read_exact(&mut len)
        .await
        .map_err(RelayError::transport)?;
    let body_len = u64::from_be_bytes(len);
    if body_len > max_body {
        return Err(RelayError::Invalid(format!(
            "a body of {body_len} bytes is over the {max_body}-byte limit"
        )));
    }
    let mut body = vec![0u8; body_len as usize];
    recv.read_exact(&mut body)
        .await
        .map_err(RelayError::transport)?;
    let header = serde_json::from_slice(&header).map_err(|e| RelayError::Invalid(e.to_string()))?;
    Ok((header, body))
}
