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

    /// One share in sum — its count, span and photos a month, and its
    /// places and busiest days when it carries facts — given only when that
    /// hub's owner let agents into the share.
    fn summary(&self, peer: i64, share: i64) -> Result<Value, String>;

    /// The hubs this one is paired with, from what this hub already knows —
    /// nothing is asked of them: `{hubs: [{peer, name, paired_at, shared:
    /// [{share, name, content, memory, agents, space}], spaces: [name]}]}`.
    /// What each shares back is `shares`'s to ask.
    fn hubs(&self) -> Result<Value, String>;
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

    fn summary(&self, _peer: i64, _share: i64) -> Result<Value, String> {
        Err(NOT_SHARING.to_string())
    }

    fn hubs(&self) -> Result<Value, String> {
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
        json!({
            "name": "get_peer_summary",
            "description": "One share from list_peer_shares in sum: how many photos, their span and photos a month — and, when the share carries facts, the places most photographed and the busiest days. The cheap first call before searching a share. The other hub answers by its owner's rules and records that an agent asked.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "peer": { "type": "integer" },
                    "share": { "type": "integer" },
                },
                "required": ["peer", "share"],
            },
        }),
        json!({
            "name": "search_everywhere",
            "description": "One search across this library and every share other hubs have let agents search: the same words, asked of each, answers kept apart by where they came from. This library's part needs search_photos too. A share that carries no places or descriptions cannot be searched by words and is listed under `skipped`; a hub that is offline is named under `unreachable`. Every hub asked records the words, so search for what the person wants.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "description": "Max results from each place (default 10, at most 50)." },
                },
                "required": ["query"],
            },
        }),
        json!({
            "name": "list_hubs",
            "description": "The other Tessera hubs this library is paired with: each one's name, when it paired, what this library shares with it (and with what dials), and the spaces it is a member of. Read from this library alone — nothing is sent anywhere. Whose hub each is appears only for an agent the owner lets see people.",
            "inputSchema": { "type": "object", "properties": {} },
        }),
    ]
}

/// Whether `name` is one of the peer tools.
pub fn is_peer_tool(name: &str) -> bool {
    matches!(
        name,
        "list_peer_shares"
            | "search_peer_share"
            | "view_peer_photo"
            | "get_peer_summary"
            | "search_everywhere"
            | "list_hubs"
    )
}

/// Dispatch a peer tool; `None` when `name` is not one of ours.
pub fn call<S: Library>(conn: &Connection<'_, S>, name: &str, args: &Value) -> Option<ToolResult> {
    Some(match name {
        "list_peer_shares" => conn.peers().shares().map_err(ToolError::Failed),
        "search_peer_share" => search(conn, args),
        "view_peer_photo" => look(conn, args),
        "get_peer_summary" => summary(conn, args),
        "search_everywhere" => everywhere(conn, args),
        "list_hubs" => hubs(conn),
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

fn summary<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let peer = tools::i64_arg(args, "peer")?;
    let share = tools::i64_arg(args, "share")?;
    let mut sum = conn
        .peers()
        .summary(peer, share)
        .map_err(ToolError::Failed)?;
    sum["peer"] = json!(peer);
    Ok(sum)
}

/// How many photos `search_everywhere` takes from each place at most.
const EVERYWHERE_DEFAULT: u64 = 10;
const EVERYWHERE_MAX: u64 = 50;

/// The same words asked of this library and of every share open to agents,
/// answered apart (spec §9.3: passthrough "transparent to the agent").
///
/// This library's part goes through `search_photos` and its grant, so an
/// agent the owner kept out of local search gets nothing local here either.
/// Each share is asked through its own hub, which answers by its owner's
/// rules and records the question; nothing is merged across owners, so an
/// answer always says whose it is.
fn everywhere<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .ok_or_else(|| ToolError::Failed("search_everywhere needs a query".into()))?;
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(EVERYWHERE_DEFAULT)
        .clamp(1, EVERYWHERE_MAX);

    let library = if crate::protocol::granted(conn.store(), conn.agent(), "search_photos")? {
        let found = tools::call(
            conn,
            "search_photos",
            &json!({ "query": query, "limit": limit }),
        )?;
        json!({ "photos": found["photos"] })
    } else {
        json!({ "not_granted": "search_photos is not granted to this agent, so this library was not searched" })
    };

    let (mut shares, mut skipped, mut unreachable) = (Vec::new(), Vec::new(), Vec::new());
    let mut closed = Value::Array(Vec::new());
    match conn.peers().shares() {
        Err(e) => unreachable.push(json!(e)),
        Ok(open) => {
            closed = open["closed_to_agents"].clone();
            unreachable.extend(open["unreachable"].as_array().cloned().unwrap_or_default());
            for s in open["shares"].as_array().into_iter().flatten() {
                let (Some(peer), Some(share)) = (s["peer"].as_i64(), s["share"].as_i64()) else {
                    continue;
                };
                let whose = json!({
                    "peer": peer,
                    "peer_name": s["peer_name"],
                    "share": share,
                    "name": s["name"],
                });
                // Words find only places and descriptions; a share that
                // carries neither would answer with a refusal, not "none".
                if s["memory"] == "none" {
                    let mut w = whose;
                    w["why"] = json!("carries no places or descriptions to search by words");
                    skipped.push(w);
                    continue;
                }
                let question = json!({ "text": query, "limit": limit });
                match conn.peers().search(peer, share, &question) {
                    Ok(answer) => {
                        let mut w = whose;
                        w["total"] = answer["total"].clone();
                        w["photos"] = answer["photos"].clone();
                        shares.push(w);
                    }
                    Err(e) => {
                        let mut w = whose;
                        w["why"] = json!(e);
                        skipped.push(w);
                    }
                }
            }
        }
    }
    Ok(json!({
        "query": query,
        "library": library,
        "shares": shares,
        "skipped": skipped,
        "closed_to_agents": closed,
        "unreachable": unreachable,
    }))
}

/// The directory of paired hubs, from this library alone. Whose each is
/// comes from the face layer, so it is told only to an agent that may be
/// told about people (Design Law 7).
fn hubs<S: Library>(conn: &Connection<'_, S>) -> ToolResult {
    let mut out = conn.peers().hubs().map_err(ToolError::Failed)?;
    if tools::sees_people(conn.store(), conn.agent())? {
        let anchors = conn.store().peer_anchors()?;
        for hub in out["hubs"].as_array_mut().into_iter().flatten() {
            let Some(id) = hub["peer"].as_i64() else {
                continue;
            };
            if let Some(a) = anchors.iter().find(|a| a.peer.0 == id) {
                hub["person"] = json!(a.person.as_ref().map(|p| &p.name));
            }
        }
    }
    Ok(out)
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
