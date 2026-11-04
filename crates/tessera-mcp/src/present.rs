//! The presentation seam (spec §8.3): tools that drive the owner's screen.
//!
//! The premise is that the screen is a **shared workspace** — the human
//! talks, the agent drives, and both are looking at the same thing. That only
//! works if the agent knows whether anyone is actually looking, so every
//! presentation tool reports back whether a screen took the view (`shown`).
//! Attached, the tool drives the GUI; headless, it still returns the data and
//! URLs, and the agent describes instead of pointing.
//!
//! Nothing here reaches a screen by itself: [`Presenter`] is a seam the
//! daemon fills (by broadcasting to connected GUIs) and the stdio binary
//! leaves as [`NoScreen`].

use serde::Serialize;
use serde_json::{json, Value};

use tessera_core::{AlbumId, Entity, PhotoId};

use crate::tools::{self, ToolError, ToolResult};
use crate::{Connection, Library};

/// What the agent asked the screen to show.
///
/// Views are deliberately coarse — they name places in the GUI the owner
/// already knows, so an agent-driven jump lands somewhere familiar rather
/// than in a bespoke agent-only surface.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "view", rename_all = "snake_case")]
pub enum View {
    /// Open one photo full-size.
    Photo {
        /// The photo to open.
        photo_id: i64,
    },
    /// Show an arbitrary set of photos as a grid, under a heading.
    Results {
        /// What this set is — shown as the view's title.
        title: String,
        /// The photos, in the order the agent chose.
        photo_ids: Vec<i64>,
    },
    /// Open an album.
    Album {
        /// The album to open.
        album_id: i64,
    },
    /// Open a detected event (a trip, a gathering).
    Event {
        /// The event to open.
        event_id: i64,
    },
    /// Open a person cluster from the opt-in face pass.
    Person {
        /// The cluster to open.
        cluster_id: i64,
    },
    /// Go to the timeline.
    Timeline,
    /// Go to the highlight reel.
    Highlights,
    /// Put a few photos side by side.
    Comparison {
        /// The photos to compare, left to right.
        photo_ids: Vec<i64>,
    },
    /// Show a draft edit for the owner to accept or reject — a proposal, not
    /// a change: nothing is saved until they say so (spec §8.3).
    EditPreview {
        /// The photo the draft was composed from.
        photo_id: i64,
        /// Where the draft image can be fetched.
        preview_url: String,
        /// What was applied, as the op list.
        ops: serde_json::Value,
    },
    /// Show how the library's entities connect, optionally centered on one.
    Graph {
        /// The entity at the center, when the agent named one.
        focus_entity: Option<i64>,
        /// Entities in view: `{id, kind, label, photos}`.
        nodes: Vec<serde_json::Value>,
        /// Co-appearance links: `{a, b, photos}`.
        edges: Vec<serde_json::Value>,
    },
}

/// A screen the agent can drive.
pub trait Presenter {
    /// Show `view`, returning whether a screen took it.
    ///
    /// `false` is not an error: it means the owner is headless right now, and
    /// the calling tool still returns its data.
    fn present(&self, view: &View) -> bool;
}

/// The headless presenter: no screen is attached, so nothing is shown.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoScreen;

impl Presenter for NoScreen {
    fn present(&self, _view: &View) -> bool {
        false
    }
}

impl Presenter for &dyn Presenter {
    fn present(&self, view: &View) -> bool {
        (**self).present(view)
    }
}

/// The presentation tools (spec §8.3), for `tools/list`.
pub fn definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "display_photo",
            "description": "PRESENTATION — open one photo full-size on the owner's screen. Returns the photo's facts and URLs, plus `shown`: when it is false no screen is attached, so describe the photo instead of pointing at it.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "integer" } },
                "required": ["id"],
            },
        }),
        json!({
            "name": "display_results",
            "description": "PRESENTATION — put a set of photos on screen as a titled grid. Give `photo_ids` to show a set you have already chosen, or `query` to run a keyword search and show what it finds.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "photo_ids": { "type": "array", "items": { "type": "integer" } },
                    "query": { "type": "string" },
                    "title": { "type": "string", "description": "Heading for the grid; defaults to the query." },
                    "limit": { "type": "integer", "description": "Max results for a query (default 50)." },
                },
            },
        }),
        json!({
            "name": "show_comparison",
            "description": "PRESENTATION — put 2 to 4 photos side by side, for \"which of these is better?\" moments.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "photo_ids": { "type": "array", "items": { "type": "integer" } },
                },
                "required": ["photo_ids"],
            },
        }),
        json!({
            "name": "open_album",
            "description": "PRESENTATION — open an album on screen.",
            "inputSchema": {
                "type": "object",
                "properties": { "album_id": { "type": "integer" } },
                "required": ["album_id"],
            },
        }),
        json!({
            "name": "show_timeline",
            "description": "PRESENTATION — go to the timeline (the library's default view), newest first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "description": "How many recent photos to return (default 50)." },
                },
            },
        }),
        json!({
            "name": "navigate_to",
            "description": "PRESENTATION — go somewhere the owner already knows: \"timeline\", \"highlights\", \"album:{id}\", \"event:{id}\", \"person:{id}\", or \"search:{words}\".",
            "inputSchema": {
                "type": "object",
                "properties": { "target": { "type": "string" } },
                "required": ["target"],
            },
        }),
        json!({
            "name": "show_graph",
            "description": "PRESENTATION — show how the library's entities connect, by how often they appear in the same photos. Pass `focus_entity` to center it on one. Returns the same nodes and edges it draws.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "focus_entity": { "type": "integer" },
                    "limit": { "type": "integer", "description": "Max entities in view (default 12)." },
                },
            },
        }),
    ]
}

/// Presentation tools are granted by default: they show the owner their own
/// library on the owner's own screen, they cannot read anything the read
/// tools couldn't, and the vault stays invisible through them (Design Law 6).
/// An owner who doesn't want an agent taking the wheel revokes them by name.
pub fn is_presentation_tool(name: &str) -> bool {
    definitions()
        .iter()
        .any(|d| d["name"].as_str() == Some(name))
}

/// Dispatch a presentation tool; `None` when `name` is not one of ours.
pub fn call<S: Library>(conn: &Connection<'_, S>, name: &str, args: &Value) -> Option<ToolResult> {
    Some(match name {
        "display_photo" => display_photo(conn, args),
        "display_results" => display_results(conn, args),
        "show_comparison" => show_comparison(conn, args),
        "open_album" => open_album(conn, args),
        "show_timeline" => show_timeline(conn, args),
        "navigate_to" => navigate_to(conn, args),
        "show_graph" => show_graph(conn, args),
        _ => return None,
    })
}

/// Every presentation tool answers the same two questions: what is on screen,
/// and did a screen actually take it.
fn shown(conn: &Connection<'_, impl Library>, view: View, mut payload: Value) -> ToolResult {
    let shown = conn.present(&view);
    payload["shown"] = json!(shown);
    payload["view"] = serde_json::to_value(&view).unwrap_or(Value::Null);
    Ok(payload)
}

fn display_photo<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let id = PhotoId(tools::i64_arg(args, "id")?);
    let Some(photo) = tools::visible(conn.store(), id)? else {
        return Err(ToolError::Failed(format!("photo {} not found", id.0)));
    };
    let summary = tools::photo_summary(conn.store(), photo)?;
    shown(
        conn,
        View::Photo { photo_id: id.0 },
        json!({
            "photo": summary,
            "file_url": format!("/api/photos/{}/file", id.0),
            "thumb_url": format!("/api/photos/{}/thumb", id.0),
        }),
    )
}

fn display_results<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let store = conn.store();
    let query = args.get("query").and_then(Value::as_str);
    let limit = tools::usize_arg(args, "limit", 50);

    let ids: Vec<PhotoId> = match args.get("photo_ids").and_then(Value::as_array) {
        Some(list) => list.iter().filter_map(Value::as_i64).map(PhotoId).collect(),
        None => {
            let query = query.ok_or_else(|| {
                ToolError::Failed("display_results needs photo_ids or query".into())
            })?;
            store.search(query, limit)?
        }
    };

    let mut photos = Vec::new();
    let mut visible_ids = Vec::new();
    for id in ids {
        // Vaulted photos drop out silently: a set the agent assembled from
        // its own ids should not become a way to learn what is hidden.
        if let Some(photo) = tools::visible(store, id)? {
            visible_ids.push(id.0);
            photos.push(tools::photo_summary(store, photo)?);
        }
    }

    let title = args
        .get("title")
        .and_then(Value::as_str)
        .or(query)
        .unwrap_or("Selected photos")
        .to_string();
    shown(
        conn,
        View::Results {
            title,
            photo_ids: visible_ids,
        },
        json!({ "photos": photos }),
    )
}

fn show_comparison<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let list = args
        .get("photo_ids")
        .and_then(Value::as_array)
        .ok_or_else(|| ToolError::Failed("missing array argument: photo_ids".into()))?;
    if !(2..=4).contains(&list.len()) {
        return Err(ToolError::Failed(format!(
            "compare 2 to 4 photos at a time (got {})",
            list.len()
        )));
    }

    let mut photos = Vec::new();
    let mut ids = Vec::new();
    for id in list.iter().filter_map(Value::as_i64).map(PhotoId) {
        // Named photos are different from assembled sets: if the agent asked
        // for this one by id, say plainly that it isn't there.
        let Some(photo) = tools::visible(conn.store(), id)? else {
            return Err(ToolError::Failed(format!("photo {} not found", id.0)));
        };
        ids.push(id.0);
        photos.push(tools::photo_summary(conn.store(), photo)?);
    }
    shown(
        conn,
        View::Comparison {
            photo_ids: ids.clone(),
        },
        json!({ "photos": photos }),
    )
}

fn open_album<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let album_id = AlbumId(tools::i64_arg(args, "album_id")?);
    let not_found = || ToolError::Failed(format!("album {} not found", album_id.0));
    let Some(album) = conn.store().get_album(album_id)? else {
        return Err(not_found());
    };
    // An album gathered from a suggestion about people is named for them
    // and holds the photos the face layer picked as theirs: to an agent not
    // let see people, it does not exist (Design Law 7).
    if tessera_core::suggest::gathered_by_faces(conn.store(), album_id)?
        && !tools::sees_people(conn.store(), conn.agent())?
    {
        return Err(not_found());
    }
    let photo_ids: Vec<i64> = conn
        .store()
        .album_photos(album_id)?
        .into_iter()
        .map(|p| p.0)
        .collect();
    shown(
        conn,
        View::Album {
            album_id: album_id.0,
        },
        json!({ "album": { "id": album.id.0, "name": album.name }, "photo_ids": photo_ids }),
    )
}

fn show_timeline<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let limit = tools::usize_arg(args, "limit", 50);
    let store = conn.store();
    let mut photos = store.list_active_by_time()?;
    photos.retain(|p| !p.is_vaulted());
    photos.reverse();
    photos.truncate(limit);
    let mut out = Vec::new();
    for p in photos {
        out.push(tools::photo_summary(store, p)?);
    }
    shown(conn, View::Timeline, json!({ "photos": out }))
}

fn navigate_to<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let target = tools::str_arg(args, "target")?.trim();
    let (kind, rest) = match target.split_once(':') {
        Some((k, r)) => (k, r.trim()),
        None => (target, ""),
    };
    match kind {
        "timeline" => shown(conn, View::Timeline, json!({})),
        "highlights" => shown(conn, View::Highlights, json!({})),
        "search" => {
            let mut args = json!({ "query": rest });
            args["title"] = json!(rest);
            display_results(conn, &args)
        }
        "album" => open_album(conn, &json!({ "album_id": parse_id(rest, "album")? })),
        "event" => {
            let id = parse_id(rest, "event")?;
            if !conn.store().list_events()?.iter().any(|e| e.id.0 == id) {
                return Err(ToolError::Failed(format!("event {id} not found")));
            }
            shown(conn, View::Event { event_id: id }, json!({}))
        }
        "person" => {
            let id = parse_id(rest, "person")?;
            // Opening someone's page says they exist, and the owner's screen
            // then shows their name: only for an agent granted people.
            if !tools::sees_people(conn.store(), conn.agent())? {
                return Err(ToolError::Failed(
                    "people are not shared with this agent — the owner grants the faces tools"
                        .into(),
                ));
            }
            if !conn
                .store()
                .list_people()?
                .iter()
                .any(|p| p.cluster_id == id)
            {
                return Err(ToolError::Failed(format!("person cluster {id} not found")));
            }
            shown(conn, View::Person { cluster_id: id }, json!({}))
        }
        other => Err(ToolError::Failed(format!(
            "unknown target \"{other}\" — use timeline, highlights, album:{{id}}, event:{{id}}, person:{{id}}, or search:{{words}}"
        ))),
    }
}

fn parse_id(rest: &str, what: &str) -> Result<i64, ToolError> {
    rest.parse()
        .map_err(|_| ToolError::Failed(format!("{what} target needs a numeric id, got \"{rest}\"")))
}

/// Co-appearance: two entities are connected by how many photos hold both.
/// The graph is computed from `entity_appearance` rather than stored, so it
/// is always current with the last brain rebuild and needs no new table.
fn show_graph<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let store = conn.store();
    let limit = tools::usize_arg(args, "limit", 12);
    let focus = args.get("focus_entity").and_then(Value::as_i64);

    let mut entities: Vec<(Entity, Vec<PhotoId>)> = Vec::new();
    for entity in store.list_entities(None)? {
        // The vault never enters the graph: an edge is evidence of a photo.
        let mut photos = Vec::new();
        for id in store.entity_photos(entity.id)? {
            if tools::visible(store, id)?.is_some() {
                photos.push(id);
            }
        }
        entities.push((entity, photos));
    }
    if let Some(focus) = focus {
        if !entities.iter().any(|(e, _)| e.id.0 == focus) {
            return Err(ToolError::Failed(format!("entity {focus} not found")));
        }
    }
    entities.sort_by_key(|(e, photos)| (std::cmp::Reverse(photos.len()), e.id.0));

    // With a focus, keep it and whatever it actually co-appears with; without
    // one, the busiest entities in the library.
    let kept: Vec<&(Entity, Vec<PhotoId>)> = match focus {
        Some(focus) => {
            let center = entities.iter().find(|(e, _)| e.id.0 == focus).unwrap();
            let center_photos: std::collections::HashSet<i64> =
                center.1.iter().map(|p| p.0).collect();
            let mut kept: Vec<&(Entity, Vec<PhotoId>)> = vec![center];
            kept.extend(
                entities
                    .iter()
                    .filter(|(e, photos)| {
                        e.id.0 != focus && photos.iter().any(|p| center_photos.contains(&p.0))
                    })
                    .take(limit.saturating_sub(1)),
            );
            kept
        }
        None => entities.iter().take(limit).collect(),
    };

    let nodes: Vec<Value> = kept
        .iter()
        .map(|(e, photos)| {
            json!({
                "id": e.id.0,
                "kind": e.kind,
                "label": e.label,
                "photos": photos.len(),
            })
        })
        .collect();

    let mut edges = Vec::new();
    for (i, (a, a_photos)) in kept.iter().enumerate() {
        let a_set: std::collections::HashSet<i64> = a_photos.iter().map(|p| p.0).collect();
        for (b, b_photos) in kept.iter().skip(i + 1) {
            let together = b_photos.iter().filter(|p| a_set.contains(&p.0)).count();
            if together > 0 {
                edges.push(json!({ "a": a.id.0, "b": b.id.0, "photos": together }));
            }
        }
    }

    shown(
        conn,
        View::Graph {
            focus_entity: focus,
            nodes: nodes.clone(),
            edges: edges.clone(),
        },
        json!({ "nodes": nodes, "edges": edges }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn views_serialize_with_a_tag_the_gui_can_switch_on() {
        assert_eq!(
            serde_json::to_value(View::Photo { photo_id: 7 }).unwrap(),
            json!({ "view": "photo", "photo_id": 7 })
        );
        assert_eq!(
            serde_json::to_value(View::Timeline).unwrap(),
            json!({ "view": "timeline" })
        );
        assert_eq!(
            serde_json::to_value(View::Results {
                title: "red trucks".into(),
                photo_ids: vec![1, 2],
            })
            .unwrap(),
            json!({ "view": "results", "title": "red trucks", "photo_ids": [1, 2] })
        );
    }

    #[test]
    fn headless_never_claims_a_screen() {
        assert!(!NoScreen.present(&View::Timeline));
    }
}
