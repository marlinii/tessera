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
        /// The certificate of the relay the redeeming hub is reachable
        /// through, so the inviting hub can reach it there too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relay_tls: Option<tessera_relay::tls::Pin>,
    },
    /// A pairing code's exchange (see `code`): which code, by its first
    /// words, and the asker's SPAKE2 message. Answered with this hub's, and
    /// the invite sealed under the key they agree on. Any key may ask.
    Code {
        /// The code's first two words.
        place: String,
        /// The asker's SPAKE2 message, hex.
        msg: String,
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
    /// Take a photo out of a space. Only a member the owner let remove
    /// photos may; the photo leaves the space, never the owner's library.
    Remove {
        /// The share the asker is a member through.
        share: i64,
        /// The photo, by content hash.
        photo: String,
    },
    /// A question from one of the asker's agents (spec §9.3, "agent
    /// passthrough"): which photos in a share fit. Answered only when the
    /// owner has let agents into that share.
    Ask {
        /// The share to search.
        share: i64,
        /// What to look for.
        question: Question,
    },
    /// One of the asker's agents looking at a photo (spec §8.7). Answered
    /// with its preview — never the original — only when the owner has let
    /// agents into the share *and* the share carries pictures: the two
    /// switches the owner already turns, agreeing.
    Look {
        /// The share it is reached through.
        share: i64,
        /// The photo, by content hash.
        photo: String,
    },
    /// One of the asker's agents asking what a share holds, in sum (spec
    /// §8.1 `get_overview`, through §9.3 passthrough): how many photos and
    /// when, and — when the share carries facts — where. Answered only when
    /// the owner has let agents into the share, from exactly what the
    /// share's list would hand the peer.
    Summary {
        /// The share.
        share: i64,
    },
}

/// What a peer's agent asks of a share. Every part is optional and every
/// part given must hold.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Question {
    /// Words to find in what the share says about each photo — its place,
    /// and its description when the share carries one.
    #[serde(default)]
    pub text: Option<String>,
    /// A town, or a county or state, as the share names places.
    #[serde(default)]
    pub place: Option<String>,
    /// Taken at or after, Unix ms.
    #[serde(default)]
    pub from: Option<i64>,
    /// Taken before, Unix ms.
    #[serde(default)]
    pub to: Option<i64>,
    /// How many photos to send back at most.
    #[serde(default)]
    pub limit: Option<usize>,
}

impl Question {
    /// The question in a few words, for the owner's audit log: what was
    /// asked is half of what the owner is shown (spec §9.3).
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(t) = &self.text {
            parts.push(format!("{t:?}"));
        }
        if let Some(p) = &self.place {
            parts.push(format!("in {p}"));
        }
        let day = |ms: i64| {
            let (y, m, d) = crate::policy::civil_date(ms);
            format!("{y}-{m:02}-{d:02}")
        };
        match (self.from, self.to) {
            // `to` is exclusive; the owner reads the last day asked about.
            (Some(a), Some(b)) => {
                let (first, last) = (day(a), day(b - 1));
                parts.push(if first == last {
                    format!("on {first}")
                } else {
                    format!("{first} to {last}")
                });
            }
            (Some(a), None) => parts.push(format!("since {}", day(a))),
            (None, Some(b)) => parts.push(format!("before {}", day(b))),
            (None, None) => {}
        }
        if parts.is_empty() {
            "anything".to_string()
        } else {
            parts.join(" ")
        }
    }
}

impl Request {
    /// A short name for the audit log.
    pub fn name(&self) -> &'static str {
        match self {
            Request::Pair { .. } => "pair",
            Request::Code { .. } => "pairing code",
            Request::Shares => "shares",
            Request::List { .. } => "list",
            Request::Fetch { .. } => "fetch",
            Request::Contribute { .. } => "contribute",
            Request::Ask { .. } => "ask",
            Request::Remove { .. } => "remove",
            Request::Look { .. } => "look",
            Request::Summary { .. } => "summary",
        }
    }

    /// The share it concerns, if it names one.
    pub fn share(&self) -> Option<i64> {
        match self {
            Request::List { share }
            | Request::Fetch { share, .. }
            | Request::Contribute { share, .. }
            | Request::Ask { share, .. }
            | Request::Look { share, .. }
            | Request::Summary { share }
            | Request::Remove { share, .. } => Some(*share),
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
