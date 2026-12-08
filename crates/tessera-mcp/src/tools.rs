//! The MCP tool surface (spec §8.1): the granted-by-default read tools.
//!
//! Every tool enforces Design Law 6 — vaulted photos never appear in any
//! result, whatever the arguments. Tool descriptions teach the tiered
//! contract (§7.2): orient with `get_overview`, answer scopes with
//! `get_summary`, and only then fan out to per-photo tools.

use serde_json::{json, Value};

use tessera_core::{
    AlbumStore, AppearanceStore, BrainStore, CaptionStore, FaceStore, NewAlbum, OcrStore, Photo,
    PhotoId, PhotoStore, PolicyStore, RollupScope, SensitivityTier, TagStore, VaultStore,
    VectorStore,
};

/// How a tool call failed.
pub enum ToolError {
    /// No tool by that name — a protocol-level error.
    UnknownTool,
    /// The tool ran and failed; the message is meant for the agent to read.
    Failed(String),
}

impl From<tessera_core::Error> for ToolError {
    fn from(e: tessera_core::Error) -> Self {
        ToolError::Failed(e.to_string())
    }
}

pub(crate) type ToolResult = Result<Value, ToolError>;

/// Whether a tool is granted when the owner has set no explicit rule.
/// Reads are granted by default (spec §8.1) — except the face tools, which
/// are **off unless faces are enabled and the owner grants them** (§8.1,
/// Design Law 7). Write tools default off, and so do the peer tools, whose
/// words leave this machine.
pub fn default_granted(tool: &str) -> bool {
    matches!(
        tool,
        "get_overview"
            | "get_summary"
            | "search_photos"
            | "get_photo_details"
            | "get_events"
            | "get_timeline"
            | "get_highlights"
            | "get_on_this_day"
            | "get_forgotten_gems"
            | "get_suggestions"
            | "find_entity"
            | "get_entity"
            | "find_similar"
    ) || crate::present::is_presentation_tool(tool)
        || crate::edit::default_granted(tool).unwrap_or(false)
}

/// What a tool lets an agent do, in the terms the *owner* cares about when
/// deciding whether to allow it. This is the vocabulary the control surface
/// groups by, so it lives here with the tools rather than being re-guessed
/// in the GUI.
pub fn category(tool: &str) -> &'static str {
    match tool {
        // Faces are their own category because they are the one extractor
        // that is off by default entirely (Design Law 7).
        "get_person_clusters" | "get_person" | "label_cluster" => "faces",
        "preview_edit" | "commit_edit" | "discard_edit" => "edit",
        "restore_photo" | "stylize" | "expand_photo" => "studio",
        // Their own category: they are the only tools whose words leave
        // this machine, to be read by someone else.
        t if crate::peers::is_peer_tool(t) => "peers",
        "record_correction" | "create_album" | "set_sensitivity" | "vault_photo" | "tag_photos"
        | "answer_suggestion" => "write",
        t if crate::present::is_presentation_tool(t) => "presentation",
        _ => "read",
    }
}

/// Every tool the server ships, with what it does, what it can do to the
/// library, and whether it is allowed when the owner has said nothing.
///
/// The owner's control surface reads this instead of hardcoding a list, so a
/// tool can never exist without showing up somewhere the owner can see it.
pub fn catalog() -> Vec<Value> {
    definitions()
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let name = t["name"].as_str()?;
            Some(json!({
                "name": name,
                "description": t["description"],
                "category": category(name),
                "default_granted": default_granted(name),
            }))
        })
        .collect()
}

/// Tool definitions for `tools/list` — the data and write tools here, plus
/// the presentation tools (spec §8.3) that drive the owner's screen.
pub fn definitions() -> Value {
    let mut all = data_and_write_definitions();
    if let Some(list) = all.as_array_mut() {
        list.extend(crate::present::definitions());
        list.extend(crate::edit::definitions());
        list.extend(crate::peers::definitions());
    }
    all
}

fn data_and_write_definitions() -> Value {
    json!([
        {
            "name": "get_overview",
            "description": "Orientation call: library stats, top entities, and recent events. Cheap — call this first.",
            "inputSchema": { "type": "object", "properties": {} },
        },
        {
            "name": "get_summary",
            "description": "A pre-written Tier-1 digest for a scope. One row answers a whole month/year/event/place — prefer this over fetching photos. Scope keys: month \"2025-03\", year \"2025\", event/place ids from get_events/get_overview.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "enum": ["person", "place", "month", "year", "event"] },
                    "id": { "type": "string", "description": "The scope key." },
                },
                "required": ["scope", "id"],
            },
        },
        {
            "name": "search_photos",
            "description": "Keyword search over filenames, places, and AI-written descriptions (full-text). Returns compact photo records.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "description": "Max results (default 25)." },
                },
                "required": ["query"],
            },
        },
        {
            "name": "get_photo_details",
            "description": "All facts for one photo: EXIF, location, stored captions, text read out of the image (OCR), tags, and appearance (kind, dominant colors, aesthetic score).",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "integer" } },
                "required": ["id"],
            },
        },
        {
            "name": "get_events",
            "description": "Detected events (trips, gatherings), newest first. Pair with get_summary(scope=\"event\") for the digest.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["trip", "gathering", "job", "milestone"] },
                },
            },
        },
        {
            "name": "get_timeline",
            "description": "The most recent photos by capture time, newest first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "description": "Max results (default 50)." },
                },
            },
        },
        {
            "name": "find_entity",
            "description": "Find the things the library knows by name — places, and identified equipment like \"index 273\" or \"pole 12\" read off a photo. Use this instead of keyword search when the owner names a specific thing: search matches any photo whose text happens to contain those characters, this matches the thing itself.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Part of the name, e.g. \"273\" or \"Dayton\"." },
                    "limit": { "type": "integer", "description": "Max results (default 20)." },
                },
                "required": ["query"],
            },
        },
        {
            "name": "get_entity",
            "description": "One thing the library knows — a place, or a piece of equipment — and every photo of it, in capture order. This is how \"every photo of pole 273\" is answered exactly.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "integer" } },
                "required": ["id"],
            },
        },
        {
            "name": "get_highlights",
            "description": "The best-looking photographs, highest aesthetic score first — the reel to show someone. Screenshots and documents are never included. Use this when asked for \"good\" or \"best\" photos rather than filtering search results yourself.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "description": "Max results (default 20)." },
                },
            },
        },
        {
            "name": "get_on_this_day",
            "description": "Photographs taken on this calendar day in earlier years, newest year first and the best-looking first within each — for \"what was I doing a year ago today\" and for surfacing a memory unasked. Screenshots, documents and anything sensitive are left out; a burst counts once.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "MM-DD or YYYY-MM-DD; today if absent. With a year, only years before it." },
                    "per_year": { "type": "integer", "description": "Max photos per year (default 6)." },
                },
            },
        },
        {
            "name": "get_forgotten_gems",
            "description": "Forgotten gems: good photographs — among the library's best quarter — taken over a year ago that the owner has never opened in Tessera, the ones at a trip or gathering or with people in them first. For surfacing a memory unasked. Never work, never anything sensitive; a burst counts once and no day gives more than two. Each says the occasion it was taken at, if any, and whether a caption says people are in it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "date": { "type": "string", "description": "YYYY-MM-DD, the day to count back from; today if absent." },
                    "limit": { "type": "integer", "description": "Max photos (default 12)." },
                },
            },
        },
        {
            "name": "get_suggestions",
            "description": "Sets of photos the library thinks are worth gathering into an album, each with a sentence to offer it in: two people the owner named, in photos together none of which has been opened; someone named who has not been photographed for years; a trip or gathering never looked at. Few by design, and only of photos taken over a year ago, never opened in Tessera, never sensitive. For bringing one up unasked, gently — say the sentence, and make the album (answer_suggestion) only if the owner says yes. Suggestions about people come only when the owner has granted this agent the faces tools.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "description": "Max suggestions (default 3)." },
                },
            },
        },
        {
            "name": "answer_suggestion",
            "description": "WRITE — answer a suggestion from get_suggestions with the owner's word: yes makes an album of its photos, named for it; no puts it away, never to be offered again. Either is a correction the owner can undo. Only on the owner's say-so. Denied unless the owner granted it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "key": { "type": "string", "description": "The suggestion's key." },
                    "yes": { "type": "boolean", "description": "true makes the album; false puts it away." },
                },
                "required": ["key", "yes"],
            },
        },
        {
            "name": "get_person_clusters",
            "description": "Anonymous (or owner-labeled) person clusters from the face pass. Off unless the owner granted this tool and agreed to let agents know about the people in their photos.",
            "inputSchema": { "type": "object", "properties": {} },
        },
        {
            "name": "get_person",
            "description": "One person cluster and its photos. Off unless the owner enabled faces and granted this tool.",
            "inputSchema": {
                "type": "object",
                "properties": { "cluster_id": { "type": "integer" } },
                "required": ["cluster_id"],
            },
        },
        {
            "name": "record_correction",
            "description": "WRITE — record a correction the brain folds in on rebuild: target \"place:{name}\" with {\"label\": ...} renames a place; \"event:{time_start_ms}\" with {\"title\": ...} retitles an event; \"asset:{label}\" with {\"label\": ...} renames a thing, merging it into that name if it already exists; \"asset-photo:{photo_id}\" with {\"assets\": [labels]} says what a photo is of, replacing what was read off it. Denied unless the owner granted it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "before": { "type": "object" },
                    "after": { "type": "object" },
                },
                "required": ["target", "after"],
            },
        },
        {
            "name": "label_cluster",
            "description": "WRITE — name an anonymous person cluster (local-only; recorded as a correction). Denied unless the owner granted it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cluster_id": { "type": "integer" },
                    "name": { "type": "string" },
                },
                "required": ["cluster_id", "name"],
            },
        },
        {
            "name": "create_album",
            "description": "WRITE — create an album, optionally with initial photos. Denied unless the owner granted it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string" },
                    "photo_ids": { "type": "array", "items": { "type": "integer" } },
                },
                "required": ["title"],
            },
        },
        {
            "name": "set_sensitivity",
            "description": "WRITE — set a photo's sensitivity tier (public-ish | personal | sensitive). Denied unless the owner granted it; vaulting is a separate tool.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "photo_id": { "type": "integer" },
                    "tier": { "type": "string", "enum": ["public-ish", "personal", "sensitive"] },
                },
                "required": ["photo_id", "tier"],
            },
        },
        {
            "name": "vault_photo",
            "description": "WRITE — vault a photo: it disappears from every tool, share, and derived layer (Design Law 6). Only the owner can unvault, in the GUI. Denied unless the owner granted it.",
            "inputSchema": {
                "type": "object",
                "properties": { "photo_id": { "type": "integer" } },
                "required": ["photo_id"],
            },
        },
        {
            "name": "tag_photos",
            "description": "WRITE — add a keyword tag to photos (user-sourced; searchable immediately). Denied unless the owner granted it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "photo_ids": { "type": "array", "items": { "type": "integer" } },
                    "tag": { "type": "string" },
                },
                "required": ["photo_ids", "tag"],
            },
        },
        {
            "name": "find_similar",
            "description": "Photos most visually similar to a given photo (nearest neighbors over stored embeddings).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "integer" },
                    "limit": { "type": "integer", "description": "Max results (default 10)." },
                },
                "required": ["id"],
            },
        },
    ])
}

/// Dispatch a `tools/call` by name. `agent` attributes writes (corrections).
pub fn call<S: crate::Library>(
    conn: &crate::Connection<'_, S>,
    name: &str,
    args: &Value,
) -> ToolResult {
    // Presentation and edit tools (spec §8.3) need the screen and the
    // editing surface, not just the store.
    if let Some(result) = crate::present::call(conn, name, args) {
        return result;
    }
    if let Some(result) = crate::edit::call(conn, name, args) {
        return result;
    }
    if let Some(result) = crate::peers::call(conn, name, args) {
        return result;
    }
    let (store, agent) = (conn.store(), conn.agent());
    let sight = || Sight::of(store, agent);
    match name {
        "get_overview" => get_overview(store),
        "get_summary" => get_summary(store, args),
        "search_photos" => search_photos(store, &sight()?, args),
        "get_photo_details" => get_photo_details(store, &sight()?, args),
        "get_events" => get_events(store, args),
        "get_timeline" => get_timeline(store, &sight()?, args),
        "get_highlights" => get_highlights(store, &sight()?, args),
        "get_on_this_day" => get_on_this_day(store, &sight()?, args),
        "get_forgotten_gems" => get_forgotten_gems(store, &sight()?, args),
        "get_suggestions" => get_suggestions(store, agent, &sight()?, args),
        "answer_suggestion" => answer_suggestion(store, agent, args),
        "find_entity" => find_entity(store, &sight()?, args),
        "get_entity" => get_entity(store, &sight()?, args),
        "find_similar" => find_similar(store, &sight()?, args),
        "get_person_clusters" => faces_on(store).and_then(|()| get_person_clusters(store)),
        "get_person" => faces_on(store).and_then(|()| get_person(store, &sight()?, args)),
        "record_correction" => record_correction(store, agent, args),
        "label_cluster" => faces_on(store).and_then(|()| label_cluster(store, agent, args)),
        "create_album" => create_album(store, args),
        "set_sensitivity" => set_sensitivity(store, args),
        "vault_photo" => vault_photo(store, args),
        "tag_photos" => tag_photos(store, args),
        _ => Err(ToolError::UnknownTool),
    }
}

// ---------------------------------------------------------------------------
// Tools
// ---------------------------------------------------------------------------

fn get_overview<S: PhotoStore + AlbumStore + BrainStore>(store: &S) -> ToolResult {
    let mut entities = Vec::new();
    for e in store.list_entities(None)? {
        entities.push(json!({
            "id": e.id.0,
            "kind": e.kind,
            "label": e.label,
            "photos": store.entity_photos(e.id)?.len(),
        }));
    }
    entities.sort_by_key(|e| std::cmp::Reverse(e["photos"].as_u64().unwrap_or(0)));
    entities.truncate(10);

    let recent_events: Vec<Value> = store
        .list_events()?
        .into_iter()
        .take(5)
        .map(|e| {
            json!({
                "id": e.id.0,
                "kind": e.kind,
                "title": e.title,
                "place": e.place,
                "time_start": e.time_start.0,
                "time_end": e.time_end.0,
            })
        })
        .collect();

    Ok(json!({
        "photos": store.count()?,
        "albums": store.list_albums()?.len(),
        "top_entities": entities,
        "recent_events": recent_events,
    }))
}

fn get_summary<S: BrainStore>(store: &S, args: &Value) -> ToolResult {
    let scope_str = str_arg(args, "scope")?;
    let key = str_arg(args, "id")?;
    let scope = RollupScope::parse(scope_str)
        .map_err(|_| ToolError::Failed(format!("unknown scope: {scope_str}")))?;
    let Some(rollup) = store.get_rollup(scope, key)? else {
        return Err(ToolError::Failed(format!(
            "no rollup for {scope_str}/{key} — the brain pass may not have run yet"
        )));
    };
    Ok(json!({
        "scope": rollup.scope,
        "scope_id": rollup.scope_id,
        "summary": rollup.summary_text,
        "stats": serde_json::from_str::<Value>(&rollup.stats_json)
            .unwrap_or(Value::Null),
        "updated_at": rollup.updated_at.0,
    }))
}

fn search_photos<S: PhotoStore>(store: &S, sight: &Sight, args: &Value) -> ToolResult {
    let query = str_arg(args, "query")?;
    let limit = usize_arg(args, "limit", 25);
    let mut out = Vec::new();
    for id in store.search(query, limit)? {
        if let Some(photo) = sight.photo(store, id)? {
            out.push(photo_summary(store, photo)?);
        }
    }
    Ok(json!({ "photos": out }))
}

fn get_photo_details<S: PhotoStore + CaptionStore + OcrStore + TagStore + AppearanceStore>(
    store: &S,
    sight: &Sight,
    args: &Value,
) -> ToolResult {
    let id = PhotoId(i64_arg(args, "id")?);
    let Some(photo) = sight.photo(store, id)? else {
        return Err(ToolError::Failed(format!("photo {} not found", id.0)));
    };
    let photo_quality = photo.quality;
    let captions: Vec<Value> = store
        .captions_for(id)?
        .into_iter()
        .map(|c| json!({ "model": c.model, "text": c.text }))
        .collect();
    let ocr: Vec<Value> = store
        .ocr_for(id)?
        .into_iter()
        .map(|r| json!({ "text": r.text, "confidence": r.confidence }))
        .collect();
    Ok(json!({
        "photo": photo_summary(store, photo)?,
        "location": store.get_location(id)?,
        "exif": store.list_exif(id)?,
        "captions": captions,
        "ocr": ocr,
        "tags": store.tags_for(id)?,
        "quality": photo_quality,
        "appearance": store.appearance_for(id)?,
    }))
}

/// Things the library knows, matched by name.
fn find_entity<S: PhotoStore + BrainStore>(store: &S, sight: &Sight, args: &Value) -> ToolResult {
    let query = str_arg(args, "query")?.trim().to_lowercase();
    if query.is_empty() {
        return Err(ToolError::Failed("find_entity needs a query".into()));
    }
    let limit = usize_arg(args, "limit", 20);
    let mut out = Vec::new();
    for entity in store.list_entities(None)? {
        if !entity.label.to_lowercase().contains(&query) {
            continue;
        }
        // Count only what the agent may see: an entity whose photos are all
        // vaulted is not a thing this agent knows about (Design Law 6).
        let mut photos = 0;
        for id in store.entity_photos(entity.id)? {
            if sight.photo(store, id)?.is_some() {
                photos += 1;
            }
        }
        if photos == 0 {
            continue;
        }
        out.push(json!({
            "id": entity.id.0,
            "kind": entity.kind,
            "label": entity.label,
            "photos": photos,
        }));
        if out.len() == limit {
            break;
        }
    }
    Ok(json!({ "entities": out }))
}

/// One thing, and every photo of it.
fn get_entity<S: PhotoStore + BrainStore>(store: &S, sight: &Sight, args: &Value) -> ToolResult {
    let id = tessera_core::EntityId(i64_arg(args, "id")?);
    let entity = store
        .list_entities(None)?
        .into_iter()
        .find(|e| e.id == id)
        .ok_or_else(|| ToolError::Failed(format!("no entity {}", id.0)))?;
    let mut photos = Vec::new();
    for photo_id in store.entity_photos(id)? {
        if let Some(photo) = sight.photo(store, photo_id)? {
            photos.push(photo_summary(store, photo)?);
        }
    }
    Ok(json!({
        "entity": { "id": entity.id.0, "kind": entity.kind, "label": entity.label },
        "photos": photos,
    }))
}

/// The highlight reel. Ranking happened at write time (Design Law 4), so this
/// is a cheap ordered read rather than something the agent has to judge.
fn get_highlights<S: PhotoStore + AppearanceStore>(
    store: &S,
    sight: &Sight,
    args: &Value,
) -> ToolResult {
    let limit = usize_arg(args, "limit", 20);
    let mut out = Vec::new();
    for id in store.best_photos(limit)? {
        if let Some(photo) = sight.photo(store, id)? {
            out.push(photo_summary(store, photo)?);
        }
    }
    Ok(json!({ "photos": out }))
}

/// Which day "on this day" means: `MM-DD` or `YYYY-MM-DD`, or today. The
/// year bounds the years searched; it defaults to this one.
pub fn which_day(date: Option<&str>) -> Result<(i32, u32, u32), ToolError> {
    let (this_year, m, d) = tessera_core::Timestamp::now().civil();
    let Some(date) = date.map(str::trim).filter(|d| !d.is_empty()) else {
        return Ok((this_year as i32, m, d));
    };
    let bad = || ToolError::Failed(format!("date should be MM-DD or YYYY-MM-DD, not {date:?}"));
    let parts: Vec<&str> = date.split('-').collect();
    let (y, m, d) = match parts.as_slice() {
        [m, d] => (
            this_year,
            m.parse().map_err(|_| bad())?,
            d.parse().map_err(|_| bad())?,
        ),
        [y, m, d] => (
            y.parse().map_err(|_| bad())?,
            m.parse().map_err(|_| bad())?,
            d.parse().map_err(|_| bad())?,
        ),
        _ => return Err(bad()),
    };
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return Err(bad());
    }
    Ok((y as i32, m, d))
}

fn get_on_this_day<S: PhotoStore + AppearanceStore>(
    store: &S,
    sight: &Sight,
    args: &Value,
) -> ToolResult {
    let (year, month, day) = which_day(args.get("date").and_then(Value::as_str))?;
    let per_year = usize_arg(args, "per_year", 6);
    let mut years: Vec<Value> = Vec::new();
    for (y, id) in store.on_this_day(month, day, year, per_year)? {
        let Some(photo) = sight.photo(store, id)? else {
            continue;
        };
        let summary = photo_summary(store, photo)?;
        match years.last_mut() {
            Some(last) if last["year"] == y => {
                if let Some(list) = last["photos"].as_array_mut() {
                    list.push(summary);
                }
            }
            _ => years.push(json!({ "year": y, "years_ago": year - y, "photos": [summary] })),
        }
    }
    Ok(json!({ "date": format!("{month:02}-{day:02}"), "years": years }))
}

fn get_forgotten_gems<S: PhotoStore + AppearanceStore>(
    store: &S,
    sight: &Sight,
    args: &Value,
) -> ToolResult {
    let (year, month, day) = which_day(args.get("date").and_then(Value::as_str))?;
    let limit = usize_arg(args, "limit", 12);
    let mut photos = Vec::new();
    for gem in store.forgotten_gems(a_year_before(year, month, day), limit)? {
        let Some(photo) = sight.photo(store, gem.photo)? else {
            continue;
        };
        let mut summary = photo_summary(store, photo)?;
        summary["occasion"] = json!(gem.occasion);
        summary["people"] = json!(gem.people);
        photos.push(summary);
    }
    Ok(json!({ "photos": photos }))
}

/// The face tools answer only while faces are on and the owner has agreed
/// to share people: what an agent is told leaves this computer, so a grant
/// alone is not enough (Design Law 7). Otherwise they say so and tell
/// nothing.
pub(crate) fn faces_on<S: FaceStore>(store: &S) -> Result<(), ToolError> {
    if tessera_core::may_share_people(store)? {
        Ok(())
    } else if tessera_core::faces_on(store)? {
        Err(ToolError::Failed(
            "the owner has not agreed to tell agents about people — they can, under \
             Faces in the app — so nothing about people can be told"
                .into(),
        ))
    } else {
        Err(ToolError::Failed(
            "faces are off in this library — nothing about people can be told".into(),
        ))
    }
}

/// Whether this agent may be told about people: only when the owner granted
/// it the face tools, and only while they have agreed to share people
/// (Design Law 7).
pub(crate) fn sees_people<S: PolicyStore + FaceStore>(
    store: &S,
    agent: &str,
) -> Result<bool, ToolError> {
    Ok((store.grant_for(agent, "get_person")? == Some(true)
        || store.grant_for(agent, "get_person_clusters")? == Some(true))
        && tessera_core::may_share_people(store)?)
}

fn get_suggestions<S: crate::Library>(
    store: &S,
    agent: &str,
    sight: &Sight,
    args: &Value,
) -> ToolResult {
    let limit = usize_arg(args, "limit", 3).min(10);
    let people = sees_people(store, agent)?;
    let mut out = Vec::new();
    for s in
        tessera_core::suggest::suggestions(store, tessera_core::Timestamp::now(), people, limit)?
    {
        // A few to show; every id, to open the rest.
        let mut shown = Vec::new();
        for id in s.photos.iter().take(6) {
            if let Some(photo) = sight.photo(store, *id)? {
                shown.push(photo_summary(store, photo)?);
            }
        }
        out.push(json!({
            "key": s.key,
            "kind": s.kind,
            "title": s.title,
            "sentence": s.sentence,
            "from": s.from.0,
            "to": s.to.0,
            "count": s.photos.len(),
            "photo_ids": s.photos.iter().map(|p| p.0).collect::<Vec<_>>(),
            "photos": shown,
        }));
    }
    Ok(json!({ "suggestions": out }))
}

fn answer_suggestion<S: crate::Library>(store: &S, agent: &str, args: &Value) -> ToolResult {
    let key = str_arg(args, "key")?;
    let yes = args
        .get("yes")
        .and_then(Value::as_bool)
        .ok_or_else(|| ToolError::Failed("missing \"yes\": true or false".into()))?;
    let people = sees_people(store, agent)?;
    match tessera_core::suggest::answer(
        store,
        key,
        yes,
        tessera_core::Timestamp::now(),
        people,
        agent,
    )? {
        None => Err(ToolError::Failed(format!(
            "nothing by {key} is suggested now — it may have been answered already"
        ))),
        Some(tessera_core::suggest::Answered::Album(album)) => {
            Ok(json!({ "album": album.0, "made": true }))
        }
        Some(tessera_core::suggest::Answered::Declined) => Ok(json!({ "declined": true })),
    }
}

/// The start of the same day a year earlier — 28 February for a 29th.
pub fn a_year_before(year: i32, month: u32, day: u32) -> tessera_core::Timestamp {
    let y = i64::from(year) - 1;
    tessera_core::Timestamp::from_civil(y, month, day)
        .or_else(|| tessera_core::Timestamp::from_civil(y, month, 28))
        .unwrap_or(tessera_core::Timestamp(0))
}

fn get_events<S: BrainStore>(store: &S, args: &Value) -> ToolResult {
    let kind = args.get("kind").and_then(Value::as_str);
    let events: Vec<Value> = store
        .list_events()?
        .into_iter()
        .filter(|e| kind.map_or(true, |k| e.kind.as_str() == k))
        .map(|e| serde_json::to_value(&e).unwrap_or(Value::Null))
        .collect();
    Ok(json!({ "events": events }))
}

fn get_timeline<S: PhotoStore>(store: &S, sight: &Sight, args: &Value) -> ToolResult {
    let limit = usize_arg(args, "limit", 50);
    // Paged, not whole-library: at 50k photos the old read cost 140ms and
    // touched every row to answer a question about the most recent fifty.
    // Vaulted photos are filtered *after* the page, so keep pulling pages
    // until the agent's limit is met or the timeline runs out.
    let mut out = Vec::new();
    let mut cursor = None;
    while out.len() < limit {
        let page = store.timeline_page(cursor, limit)?;
        if page.is_empty() {
            break;
        }
        cursor = page.last().map(|p| (p.sort_key(), p.id));
        for photo in page {
            if !sight.sees(&photo) {
                continue;
            }
            out.push(photo_summary(store, photo)?);
            if out.len() == limit {
                break;
            }
        }
    }
    Ok(json!({ "photos": out }))
}

fn find_similar<S: PhotoStore + VectorStore>(store: &S, sight: &Sight, args: &Value) -> ToolResult {
    let id = PhotoId(i64_arg(args, "id")?);
    let limit = usize_arg(args, "limit", 10);
    if sight.photo(store, id)?.is_none() {
        return Err(ToolError::Failed(format!("photo {} not found", id.0)));
    }
    for model in store.embedding_models()? {
        let Some(query) = store.get_embedding(id, &model)? else {
            continue;
        };
        // Over-fetch: the seed photo and any vaulted hits get dropped.
        let mut hits = Vec::new();
        for hit in store.nearest(&model, &query, limit + 16)? {
            if hit.photo_id == id {
                continue;
            }
            if let Some(photo) = sight.photo(store, hit.photo_id)? {
                let mut summary = photo_summary(store, photo)?;
                summary["score"] = json!(hit.score);
                hits.push(summary);
            }
            if hits.len() == limit {
                break;
            }
        }
        return Ok(json!({ "model": model, "photos": hits }));
    }
    Err(ToolError::Failed(format!(
        "photo {} has no embedding — the embed pass has not covered it yet",
        id.0
    )))
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Which vaults one agent can see into, for the length of one call.
///
/// Stricter than what the owner sees, and deliberately so: unlocking a vault
/// opens it to the person at the keyboard, not to everything that happens to
/// be connected. The owner can grant one named agent one vault (spec §9.1,
/// [`tessera_core::vault_grant`]), and even then only while it is unlocked —
/// the grant says *who* may look, the lock says *whether anyone can*.
///
/// Only the read tools take a sight. Writing to, editing, or putting on the
/// owner's screen a photo in a vault stays out of every agent's reach: a
/// grant to look is not a grant to act, and the knowledge graph never
/// contains a vaulted photo to begin with.
pub(crate) struct Sight(std::collections::HashSet<tessera_core::VaultId>);

impl Sight {
    /// What `agent` may see into right now: granted, and unlocked.
    pub(crate) fn of<S: PolicyStore + VaultStore>(
        store: &S,
        agent: &str,
    ) -> Result<Self, ToolError> {
        let mut open = std::collections::HashSet::new();
        for vault in store.unlocked_vaults()? {
            if store.grant_for(agent, &tessera_core::vault_grant(vault))? == Some(true) {
                open.insert(vault);
            }
        }
        Ok(Sight(open))
    }

    /// Whether this photo is in view.
    pub(crate) fn sees(&self, photo: &Photo) -> bool {
        photo.vault.map_or(true, |v| self.0.contains(&v))
    }

    /// The photo, if it exists and is in view.
    pub(crate) fn photo<S: PhotoStore>(
        &self,
        store: &S,
        id: PhotoId,
    ) -> Result<Option<Photo>, ToolError> {
        Ok(store.get_photo(id)?.filter(|p| self.sees(p)))
    }
}

/// The photo, if it exists and is not in a vault — what the write, edit and
/// presentation tools act on, whatever the agent may be allowed to see.
pub(crate) fn visible<S: PhotoStore>(store: &S, id: PhotoId) -> Result<Option<Photo>, ToolError> {
    Ok(store.get_photo(id)?.filter(|p| !p.is_vaulted()))
}

/// The compact record every list tool returns.
pub(crate) fn photo_summary<S: PhotoStore>(store: &S, photo: Photo) -> Result<Value, ToolError> {
    let place = store.get_location(photo.id)?.and_then(|l| l.place_name);
    Ok(json!({
        "id": photo.id.0,
        "file_path": photo.file_path,
        "taken_at": photo.taken_at.map(|t| t.0),
        "mime": photo.mime,
        "place": place,
    }))
}

pub(crate) fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::Failed(format!("missing string argument: {key}")))
}

pub(crate) fn i64_arg(args: &Value, key: &str) -> Result<i64, ToolError> {
    args.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| ToolError::Failed(format!("missing integer argument: {key}")))
}

pub(crate) fn usize_arg(args: &Value, key: &str, default: usize) -> usize {
    args.get(key)
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(default)
        .clamp(1, 500)
}

fn get_person_clusters<S: FaceStore>(store: &S) -> ToolResult {
    let people = store.list_people()?;
    Ok(json!({ "people": people }))
}

fn get_person<S: PhotoStore + FaceStore>(store: &S, sight: &Sight, args: &Value) -> ToolResult {
    let cluster = i64_arg(args, "cluster_id")?;
    let Some(person) = store
        .list_people()?
        .into_iter()
        .find(|p| p.cluster_id == cluster)
    else {
        return Err(ToolError::Failed(format!("person {cluster} not found")));
    };
    let mut photos = Vec::new();
    for id in store.person_photos(cluster)? {
        if let Some(photo) = sight.photo(store, id)? {
            photos.push(photo_summary(store, photo)?);
        }
    }
    Ok(json!({ "person": person, "photos": photos }))
}

fn record_correction<S: BrainStore>(store: &S, agent: &str, args: &Value) -> ToolResult {
    let target = str_arg(args, "target")?;
    // Undoing one of these acts on the face layer, an album or a photo; an
    // agent's word there would be carried out by the owner's undo.
    if tessera_core::owner_only_correction(target) {
        return Err(ToolError::Failed(format!(
            "{target} is the owner's to record, from their own screen; name people with \
             label_cluster, when granted"
        )));
    }
    let after = args
        .get("after")
        .filter(|v| v.is_object())
        .ok_or_else(|| ToolError::Failed("missing object argument: after".into()))?;
    let before = args.get("before").filter(|v| v.is_object());
    let id = store.record_correction(
        target,
        before.map(Value::to_string).as_deref(),
        Some(&after.to_string()),
        Some(agent),
    )?;
    Ok(json!({
        "recorded": id,
        "note": "applies on the next brain rebuild (or immediately via the daemon)",
    }))
}

fn label_cluster<S: FaceStore + BrainStore>(store: &S, agent: &str, args: &Value) -> ToolResult {
    let cluster = i64_arg(args, "cluster_id")?;
    let name = str_arg(args, "name")?;
    if !store.list_people()?.iter().any(|p| p.cluster_id == cluster) {
        return Err(ToolError::Failed(format!("person {cluster} not found")));
    }
    store.name_person(cluster, name)?;
    store.record_correction(
        &format!("person:{cluster}"),
        None,
        Some(&json!({ "name": name }).to_string()),
        Some(agent),
    )?;
    Ok(json!({ "status": "ok", "cluster_id": cluster, "name": name }))
}

fn create_album<S: AlbumStore + PhotoStore>(store: &S, args: &Value) -> ToolResult {
    let title = str_arg(args, "title")?;
    let ids: Vec<i64> = args
        .get("photo_ids")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    // Verify membership up front so a bad id doesn't leave a half-filled album.
    for &id in &ids {
        if visible(store, PhotoId(id))?.is_none() {
            return Err(ToolError::Failed(format!("photo {id} not found")));
        }
    }
    let album = store.create_album(&NewAlbum::manual(title))?;
    for &id in &ids {
        store.add_photo_to_album(album, PhotoId(id), None)?;
    }
    Ok(json!({ "album_id": album.0, "title": title, "photos": ids.len() }))
}

fn set_sensitivity<S: PhotoStore>(store: &S, args: &Value) -> ToolResult {
    let id = PhotoId(i64_arg(args, "photo_id")?);
    let tier_str = str_arg(args, "tier")?;
    let tier = SensitivityTier::parse(tier_str)
        .map_err(|_| ToolError::Failed(format!("unknown tier: {tier_str}")))?;
    // Agents may tighten or loosen tiers, but never vault/unvault this way.
    if tier == SensitivityTier::Vaulted {
        return Err(ToolError::Failed(
            "use vault_photo to vault; unvaulting is owner-only".into(),
        ));
    }
    if visible(store, id)?.is_none() {
        return Err(ToolError::Failed(format!("photo {} not found", id.0)));
    }
    store.set_sensitivity(id, tier)?;
    Ok(json!({ "photo_id": id.0, "tier": tier_str }))
}

/// Put a photo away, into a vault the owner already made.
///
/// One-way from an agent's side: an agent can hide a photo and can never take
/// it back out, or see one that is already away (Design Law 6). It cannot
/// make a vault either — where a photo goes is the owner's arrangement, and
/// an agent that could invent one could make somewhere the owner never looks.
fn vault_photo<S: PhotoStore + VaultStore>(store: &S, args: &Value) -> ToolResult {
    let id = PhotoId(i64_arg(args, "photo_id")?);
    if visible(store, id)?.is_none() {
        return Err(ToolError::Failed(format!("photo {} not found", id.0)));
    }
    let vaults = store.list_vaults()?;
    let named = args.get("vault").and_then(Value::as_str).map(str::trim);
    let vault = match (named, vaults.len()) {
        (Some(name), _) => vaults
            .iter()
            .find(|v| v.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| ToolError::Failed(format!("no vault called “{name}”")))?,
        // Naming one is optional only while there is nothing to choose
        // between; the moment there is, saying which is the agent's job.
        (None, 1) => &vaults[0],
        (None, 0) => {
            return Err(ToolError::Failed(
                "there are no vaults; the owner makes those".into(),
            ))
        }
        (None, _) => {
            return Err(ToolError::Failed(format!(
                "say which vault: {}",
                vaults
                    .iter()
                    .map(|v| format!("“{}”", v.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            )))
        }
    };
    store.put_in_vault(id, Some(vault.id))?;
    Ok(json!({ "photo_id": id.0, "vault": vault.name }))
}

fn tag_photos<S: PhotoStore + TagStore>(store: &S, args: &Value) -> ToolResult {
    let tag = str_arg(args, "tag")?;
    let ids: Vec<i64> = args
        .get("photo_ids")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default();
    if ids.is_empty() {
        return Err(ToolError::Failed("photo_ids is empty".into()));
    }
    for &id in &ids {
        if visible(store, PhotoId(id))?.is_none() {
            return Err(ToolError::Failed(format!("photo {id} not found")));
        }
    }
    for &id in &ids {
        store.add_user_tag(PhotoId(id), tag)?;
    }
    Ok(json!({ "tag": tag.trim().to_lowercase(), "photos": ids.len() }))
}
