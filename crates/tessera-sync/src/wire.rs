//! What travels between a phone and its library.
//!
//! One request is one bidirectional QUIC stream: a frame each way, framed as
//! between hubs (`tessera_relay::frame`) — a small JSON header, then the raw
//! bytes of a chunk when there is one. An answer's header has `"ok": true`
//! and what was asked for, or `"ok": false` and an `"error"` to show.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::SyncError;

/// Everything a phone can ask.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Redeem a phone invite. The only request a key the library does not
    /// know may make.
    Pair {
        /// The invite's secret, hex.
        secret: String,
        /// What the owner calls the phone.
        name: String,
        /// Its maker and model.
        model: String,
    },
    /// Say hello: the library notes when the phone was last seen, and what
    /// it is called now. Answered with the library's name.
    Hello {
        /// What the owner calls the phone.
        name: String,
        /// Its maker and model.
        model: String,
    },
    /// Which of these the library has. Answered with `have` (one flag per
    /// hash) and `partial` (hash → bytes already received, for photos begun
    /// and not finished).
    Have {
        /// Content hashes, hex; at most [`crate::MAX_ASK`].
        hashes: Vec<String>,
    },
    /// One chunk of a photo: bytes `offset..offset + body length` of the
    /// file whose content hash is `hash`. Answered with `next` (the offset
    /// to send from) until the last, then with `photo` — the library's id
    /// for it, or null when it already had it.
    Put {
        /// The whole file's content hash, hex.
        hash: String,
        /// The whole file's size.
        size: u64,
        /// Where this chunk starts.
        offset: u64,
        /// The file's name on the phone, for the library to keep it under.
        name: String,
    },
}

/// A yes, with what it says.
pub fn ok(mut with: Value) -> Value {
    if let Some(map) = with.as_object_mut() {
        map.insert("ok".into(), Value::Bool(true));
        with
    } else {
        json!({ "ok": true })
    }
}

/// A no, and why.
pub fn no(why: &str) -> Value {
    json!({ "ok": false, "error": why })
}

/// What an answer said, or why it said no.
pub fn answer(header: Value) -> Result<Value, SyncError> {
    if header["ok"].as_bool() == Some(true) {
        Ok(header)
    } else {
        Err(SyncError::Refused(
            header["error"]
                .as_str()
                .unwrap_or("the library said no")
                .to_string(),
        ))
    }
}
