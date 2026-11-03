//! The peer tools: an agent asking what other hubs share with this one
//! (spec §9.3, "agent passthrough is MCP-to-MCP").
//!
//! The agent asks this hub; this hub asks the other; the other's owner's
//! rules decide the answer, and the other's audit log records the question.
//! Nothing here filters or widens what comes back — that was decided over
//! there — and nothing comes from a copy kept here: a share collected from
//! a relay was collected for its person to look through, and the owner who
//! let agents in is the one who should be asked, live, each time.
//!
//! Off by default on this side too. These tools send words an agent chose
//! to someone else's hub, where they are kept; the owner of *this* library
//! turns them on per agent.

use serde_json::{json, Value};

use crate::tools::{self, ToolError, ToolResult};
use crate::{Connection, Library};

/// The way out to other hubs.
///
/// The daemon fills this with its hub; the stdio binary, which runs
/// without one, leaves it as [`NoPeers`], and the tools say so.
pub trait Federation {
    /// The shares each paired hub has let our agents search, live.
    fn shares(&self) -> Result<Value, String>;

    /// Ask one share a question; `question` is `{text, place, from, to,
    /// limit}` with times in Unix ms.
    fn search(&self, peer: i64, share: i64, question: &Value) -> Result<Value, String>;

    /// One photo's preview from one share, as `(mime, bytes)` — given only
    /// when that hub's owner let agents into the share and it carries
    /// pictures. `photo` is a content hash from a search.
    fn look(&self, peer: i64, share: i64, photo: &str) -> Result<(String, Vec<u8>), String>;
}

/// No hub: nothing to ask.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoPeers;

const NOT_SHARING: &str =
    "this connection has no hub to ask — sharing runs in the Tessera daemon, not here";

impl Federation for NoPeers {
    fn shares(&self) -> Result<Value, String> {
        Err(NOT_SHARING.to_string())
    }

    fn search(&self, _peer: i64, _share: i64, _question: &Value) -> Result<Value, String> {
        Err(NOT_SHARING.to_string())
    }

    fn look(&self, _peer: i64, _share: i64, _photo: &str) -> Result<(String, Vec<u8>), String> {
        Err(NOT_SHARING.to_string())
    }
}

/// The peer tools, for `tools/list`.
pub fn definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "list_peer_shares",
            "description": "What other people's Tessera hubs share with this library and have let agents search. Each share lists its peer and share ids, its name, how many photos it holds, and how much it carries (memory: none = times only, facts = places too, rich = descriptions too). Asks each hub live; one that is offline is named under `unreachable`.",
            "inputSchema": { "type": "object", "properties": {} },
        }),
        json!({
            "name": "search_peer_share",
            "description": "Search one share from list_peer_shares. The other hub answers by its owner's rules and records what you asked, so ask for what the person wants, not everything. text matches places and descriptions (every word must appear); place matches a town, county or state. Returns photos by content hash with what the share carries about each, and `total` when there were more than `limit`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "peer": { "type": "integer" },
                    "share": { "type": "integer" },
                    "text": { "type": "string" },
                    "place": { "type": "string" },
                    "date_from": { "type": "string", "description": "YYYY-MM-DD, inclusive." },
                    "date_to": { "type": "string", "description": "YYYY-MM-DD, inclusive." },
                    "limit": { "type": "integer", "description": "Max results (default 20, at most 100)." },
                },
                "required": ["peer", "share"],
            },
        }),
        json!({
            "name": "view_peer_photo",
            "description": "Look at one photo from a share found with search_peer_share: returns its preview image (never the original). Only shares whose owner let agents in AND that carry pictures allow it; otherwise the other hub says so. The other hub records that an agent looked, so look at what the person asked about, not every result.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "peer": { "type": "integer" },
                    "share": { "type": "integer" },
                    "photo": { "type": "string", "description": "The photo's content hash, from search_peer_share." },
                },
                "required": ["peer", "share", "photo"],
            },
        }),
    ]
}

/// Whether `name` is one of the peer tools.
pub fn is_peer_tool(name: &str) -> bool {
    matches!(
        name,
        "list_peer_shares" | "search_peer_share" | "view_peer_photo"
    )
}

/// Dispatch a peer tool; `None` when `name` is not one of ours.
pub fn call<S: Library>(conn: &Connection<'_, S>, name: &str, args: &Value) -> Option<ToolResult> {
    Some(match name {
        "list_peer_shares" => conn.peers().shares().map_err(ToolError::Failed),
        "search_peer_share" => search(conn, args),
        "view_peer_photo" => look(conn, args),
        _ => return None,
    })
}

fn search<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let peer = tools::i64_arg(args, "peer")?;
    let share = tools::i64_arg(args, "share")?;
    let text = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);
    let day = |k: &str, next: bool| -> Result<Option<i64>, ToolError> {
        text(k)
            .map(|d| {
                day_ms(&d)
                    .map(|ms| if next { ms + 86_400_000 } else { ms })
                    .ok_or_else(|| {
                        ToolError::Failed(format!("{k} should be YYYY-MM-DD, not {d:?}"))
                    })
            })
            .transpose()
    };
    let question = json!({
        "text": text("text"),
        "place": text("place"),
        "from": day("date_from", false)?,
        "to": day("date_to", true)?,
        "limit": args.get("limit").and_then(Value::as_u64),
    });
    conn.peers()
        .search(peer, share, &question)
        .map_err(ToolError::Failed)
}

fn look<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let peer = tools::i64_arg(args, "peer")?;
    let share = tools::i64_arg(args, "share")?;
    let photo = args
        .get("photo")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| ToolError::Failed("photo (a content hash) is required".into()))?;
    let (mime, bytes) = conn
        .peers()
        .look(peer, share, photo)
        .map_err(ToolError::Failed)?;
    Ok(json!({
        "peer": peer,
        "share": share,
        "photo": photo,
        "bytes": bytes.len(),
        crate::protocol::IMAGE_KEY: { "mimeType": mime, "data": crate::protocol::base64(&bytes) },
    }))
}

/// Midnight UTC at the start of a `YYYY-MM-DD` day, as Unix ms.
fn day_ms(date: &str) -> Option<i64> {
    let mut parts = date.trim().splitn(3, '-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    tessera_core::Timestamp::from_civil(y, m, d).map(|t| t.0)
}

#[cfg(test)]
mod tests {
    use super::day_ms;

    #[test]
    fn a_day_is_its_midnight_utc() {
        assert_eq!(day_ms("1970-01-01"), Some(0));
        assert_eq!(day_ms("2024-05-01"), Some(1_714_521_600_000));
        assert_eq!(day_ms("2024-03-01"), Some(1_709_251_200_000));
        assert_eq!(day_ms("2024-13-01"), None);
        assert_eq!(day_ms("May 1"), None);
    }
}
