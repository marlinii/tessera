//! MCP resources (spec §8.5) — context dumps for simpler agents.
//!
//! "A dumb agent reads resources and is well-informed; a smart agent
//! composes tools." Each resource is a JSON snapshot assembled from the same
//! tiered data the tools serve, and each is governed by the permission
//! engine under its own URI (so the owner can grant `memory://people` to one
//! agent and not another). Only resources with data behind them are listed —
//! precision over delight extends to the catalog itself.

use serde_json::{json, Value};

use tessera_core::{
    AlbumStore, BrainStore, EntityKind, FaceStore, OcrStore, PhotoStore, RollupScope,
};

use crate::tools::ToolError;

/// Whether a resource is readable when the owner has set no explicit rule.
/// Mirrors the tool defaults: brain/library reads are open; people are off
/// unless faces are enabled and granted (spec §8.1, Design Law 7).
pub fn default_granted(uri: &str) -> bool {
    match uri {
        "memory://people" => false,
        u => {
            u == "memory://overview"
                || u == "memory://places"
                || u == "memory://events/recent"
                || u.starts_with("memory://timeline/")
        }
    }
}

/// The concrete resources available right now (timeline years come from the
/// library's year rollups, so the catalog only offers what exists).
pub fn catalog<S>(store: &S) -> Vec<Value>
where
    S: BrainStore + FaceStore,
{
    let mut out = vec![
        json!({
            "uri": "memory://overview",
            "name": "Library overview",
            "description": "Stats, top entities, recent events, and year digests — the orientation read.",
            "mimeType": "application/json",
        }),
        json!({
            "uri": "memory://places",
            "name": "Places",
            "description": "Recurring places with their pre-written digests.",
            "mimeType": "application/json",
        }),
        json!({
            "uri": "memory://events/recent",
            "name": "Recent events",
            "description": "The latest detected trips and gatherings, with digests.",
            "mimeType": "application/json",
        }),
    ];
    if let Ok(years) = store.list_rollups(RollupScope::Year) {
        for r in years {
            out.push(json!({
                "uri": format!("memory://timeline/{}", r.scope_id),
                "name": format!("Timeline {}", r.scope_id),
                "description": format!("The {} year digest and its dated photos.", r.scope_id),
                "mimeType": "application/json",
            }));
        }
    }
    // People only exist as a resource when the (opt-in) face pass produced
    // clusters; an empty catalog entry would advertise a disabled feature.
    if store.list_people().map(|p| !p.is_empty()).unwrap_or(false) {
        out.push(json!({
            "uri": "memory://people",
            "name": "People",
            "description": "Labeled and anonymous person clusters (opt-in face pass).",
            "mimeType": "application/json",
        }));
    }
    out
}

/// Read one resource by URI.
pub fn read<S>(store: &S, uri: &str) -> Result<Value, ToolError>
where
    S: PhotoStore + AlbumStore + OcrStore + BrainStore + FaceStore,
{
    match uri {
        "memory://overview" => overview(store),
        "memory://places" => places(store),
        "memory://events/recent" => recent_events(store),
        "memory://people" => people(store),
        u => match u.strip_prefix("memory://timeline/") {
            Some(year) => timeline(store, year),
            None => Err(ToolError::Failed(format!("unknown resource: {uri}"))),
        },
    }
}

fn overview<S: PhotoStore + AlbumStore + BrainStore>(store: &S) -> Result<Value, ToolError> {
    let years: Vec<Value> = store
        .list_rollups(RollupScope::Year)?
        .into_iter()
        .map(|r| json!({ "year": r.scope_id, "summary": r.summary_text }))
        .collect();
    let entities: Vec<Value> = store
        .list_entities(None)?
        .into_iter()
        .map(|e| json!({ "kind": e.kind, "label": e.label }))
        .collect();
    Ok(json!({
        "photos": store.count()?,
        "albums": store.list_albums()?.len(),
        "entities": entities,
        "years": years,
    }))
}

fn places<S: BrainStore>(store: &S) -> Result<Value, ToolError> {
    let mut out = Vec::new();
    for e in store.list_entities(Some(EntityKind::Place))? {
        let digest = store
            .get_rollup(RollupScope::Place, &e.id.0.to_string())?
            .map(|r| r.summary_text);
        out.push(json!({
            "label": e.label,
            "photos": store.entity_photos(e.id)?.len(),
            "summary": digest,
        }));
    }
    Ok(json!({ "places": out }))
}

fn recent_events<S: BrainStore>(store: &S) -> Result<Value, ToolError> {
    let mut out = Vec::new();
    for e in store.list_events()?.into_iter().take(10) {
        let digest = store
            .get_rollup(RollupScope::Event, &e.id.0.to_string())?
            .map(|r| r.summary_text);
        out.push(json!({
            "kind": e.kind,
            "title": e.title,
            "place": e.place,
            "time_start": e.time_start.0,
            "time_end": e.time_end.0,
            "summary": digest,
        }));
    }
    Ok(json!({ "events": out }))
}

fn people<S: FaceStore>(store: &S) -> Result<Value, ToolError> {
    Ok(json!({ "people": store.list_people()? }))
}

fn timeline<S: PhotoStore + BrainStore>(store: &S, year: &str) -> Result<Value, ToolError> {
    let Some(rollup) = store.get_rollup(RollupScope::Year, year)? else {
        return Err(ToolError::Failed(format!("no timeline for {year}")));
    };
    let photos: Vec<Value> = store
        .list_active_by_time()?
        .into_iter()
        .filter(|p| !p.is_vaulted())
        .filter(|p| {
            p.taken_at
                .map(|t| ms_year(t.0).to_string() == year)
                .unwrap_or(false)
        })
        .take(500)
        .map(|p| json!({ "id": p.id.0, "taken_at": p.taken_at.map(|t| t.0), "file_path": p.file_path }))
        .collect();
    Ok(json!({ "summary": rollup.summary_text, "photos": photos }))
}

/// Year of an epoch-ms timestamp (UTC), without a date dependency.
fn ms_year(ms: i64) -> i64 {
    // Days since epoch → civil year (Howard Hinnant's algorithm, u32 domain).
    let days = ms.div_euclid(86_400_000) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    if doy >= 306 {
        y + 1
    } else {
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn year_math() {
        // 2025-03-14 12:00 UTC and boundaries around New Year.
        assert_eq!(ms_year(1_741_953_600_000), 2025);
        assert_eq!(ms_year(1_735_689_600_000), 2025); // 2025-01-01 00:00
        assert_eq!(ms_year(1_735_689_599_999), 2024); // one ms earlier
        assert_eq!(ms_year(0), 1970);
    }
}
