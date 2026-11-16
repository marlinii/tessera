//! The editing seam and its tools (spec §8.3 `preview_edit` → `commit_edit` /
//! `discard_edit`).
//!
//! The shape of these three tools *is* the policy. An agent may compose a
//! draft and put it on the screen as often as it likes — "bigger, lower" is
//! cheap and reversible, and nothing about the library changes. Turning a
//! draft into a photograph the library holds is a different act: it is a
//! write, it is denied by default (spec §8.2), and when it happens the new
//! file records what it was made from and who asked for it.
//!
//! The original is never an operand of any of this. Every edit produces a new
//! image; the frame the owner captured stays exactly as it was on disk.

use serde_json::{json, Value};

use tessera_core::PhotoId;

use crate::present::View;
use crate::tools::{self, ToolError, ToolResult};
use crate::{Connection, Library};

/// A rendered draft waiting for a decision.
#[derive(Clone, PartialEq, Debug)]
pub struct Draft {
    /// Opaque handle for this draft.
    pub token: String,
    /// Where the draft can be fetched from (relative to the daemon).
    pub url: String,
    /// Draft width in pixels.
    pub width: u32,
    /// Draft height in pixels.
    pub height: u32,
    /// Whether a trained model generated any of it (Design Law 8) — said
    /// with every Studio draft, so nobody is shown a made picture as an
    /// edited one.
    pub generated: bool,
}

/// A draft that became a photo in the library.
#[derive(Clone, PartialEq, Debug)]
pub struct Committed {
    /// The new photo's id.
    pub photo_id: i64,
    /// Where the new file lives.
    pub file_path: String,
}

/// Composes drafts and, on confirmation, commits them.
///
/// The daemon fills this seam; a headless harness leaves it as [`NoEditor`],
/// and the tools then say plainly that there is nothing to edit with rather
/// than pretending to have drawn something.
pub trait Editor {
    /// Render `ops` over a photo, returning the draft.
    fn preview(&self, photo_id: PhotoId, ops: &Value) -> Result<Draft, String>;

    /// Commit a draft as a new photo, attributed to `by`.
    fn commit(&self, token: &str, by: &str) -> Result<Committed, String>;

    /// Throw a draft away; `false` if there was no such draft.
    fn discard(&self, token: &str) -> bool;
}

/// No editing surface: previews are refused, nothing can be committed.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoEditor;

const NOT_ATTACHED: &str =
    "no editing surface is attached — this connection can read the library but not compose images";

impl Editor for NoEditor {
    fn preview(&self, _photo_id: PhotoId, _ops: &Value) -> Result<Draft, String> {
        Err(NOT_ATTACHED.to_string())
    }

    fn commit(&self, _token: &str, _by: &str) -> Result<Committed, String> {
        Err(NOT_ATTACHED.to_string())
    }

    fn discard(&self, _token: &str) -> bool {
        false
    }
}

impl Editor for &dyn Editor {
    fn preview(&self, photo_id: PhotoId, ops: &Value) -> Result<Draft, String> {
        (**self).preview(photo_id, ops)
    }

    fn commit(&self, token: &str, by: &str) -> Result<Committed, String> {
        (**self).commit(token, by)
    }

    fn discard(&self, token: &str) -> bool {
        (**self).discard(token)
    }
}

/// The edit tools, for `tools/list`.
pub fn definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "preview_edit",
            "description": "Compose a draft over a photo and show it to the owner — nothing is saved. ops is a list like [{\"op\":\"caption\",\"text\":\"…\",\"position\":\"top|center|bottom\",\"size\":\"small|medium|large\"}]. Iterate freely: re-run with different words, position, or size until the owner is happy, then ask before committing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "photo_id": { "type": "integer" },
                    "ops": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "op": { "type": "string", "enum": ["caption"] },
                                "text": { "type": "string" },
                                "position": { "type": "string", "enum": ["top", "center", "bottom"] },
                                "size": { "type": "string", "enum": ["small", "medium", "large"] },
                            },
                            "required": ["op"],
                        },
                    },
                },
                "required": ["photo_id", "ops"],
            },
        }),
        json!({
            "name": "restore_photo",
            "description": "STUDIO — draft a restored copy of a photo (faded tones, colour cast, softness; upscale doubles a small picture) and show it to the owner. Nothing is saved: commit_edit keeps it, discard_edit throws it away. The result says whether a trained model generated any of it; say so to the owner.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "photo_id": { "type": "integer" },
                    "upscale": { "type": "boolean" },
                },
                "required": ["photo_id"],
            },
        }),
        json!({
            "name": "stylize",
            "description": "STUDIO — draft a photo redrawn in a style and show it to the owner. Styles depend on what this library has; an unknown one is refused with the list. Nothing is saved until commit_edit.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "photo_id": { "type": "integer" },
                    "style": { "type": "string" },
                },
                "required": ["photo_id", "style"],
            },
        }),
        json!({
            "name": "expand_photo",
            "description": "STUDIO — draft a photo given more room, out to an aspect ratio like \"16:9\" or \"1:1\", and show it to the owner. The whole original stays in the middle. Nothing is saved until commit_edit.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "photo_id": { "type": "integer" },
                    "aspect": { "type": "string" },
                },
                "required": ["photo_id", "aspect"],
            },
        }),
        json!({
            "name": "commit_edit",
            "description": "WRITE — keep a draft: it becomes a new photo in the library, recorded as derived from the original. The original is untouched either way. Confirm with the owner first; denied unless they granted it.",
            "inputSchema": {
                "type": "object",
                "properties": { "token": { "type": "string" } },
                "required": ["token"],
            },
        }),
        json!({
            "name": "discard_edit",
            "description": "Throw a draft away. Do this when the owner says no, rather than leaving drafts lying around.",
            "inputSchema": {
                "type": "object",
                "properties": { "token": { "type": "string" } },
                "required": ["token"],
            },
        }),
    ]
}

/// Drafting and discarding are granted by default — they change nothing the
/// owner keeps. Committing is a write, and writes ask each time (spec §8.2).
pub fn default_granted(tool: &str) -> Option<bool> {
    match tool {
        "preview_edit" | "discard_edit" => Some(true),
        "commit_edit" => Some(false),
        // Studio makes pictures that were never taken, and can take minutes
        // of the owner's computer: off until the owner turns it on.
        "restore_photo" | "stylize" | "expand_photo" => Some(false),
        _ => None,
    }
}

/// Whether `name` is one of the edit tools.
pub fn is_edit_tool(name: &str) -> bool {
    default_granted(name).is_some()
}

/// Dispatch an edit tool; `None` when `name` is not one of ours.
pub fn call<S: Library>(conn: &Connection<'_, S>, name: &str, args: &Value) -> Option<ToolResult> {
    Some(match name {
        "preview_edit" => preview_edit(conn, args),
        "commit_edit" => commit_edit(conn, args),
        "discard_edit" => discard_edit(conn, args),
        "restore_photo" => studio(
            conn,
            args,
            json!({ "op": "restore", "upscale": args["upscale"].as_bool().unwrap_or(false) }),
        ),
        "stylize" => studio(
            conn,
            args,
            json!({ "op": "stylize", "style": args["style"] }),
        ),
        "expand_photo" => studio(
            conn,
            args,
            json!({ "op": "expand", "aspect": args["aspect"] }),
        ),
        _ => return None,
    })
}

/// A Studio tool: one op, drafted and shown like any other draft.
fn studio<S: Library>(conn: &Connection<'_, S>, args: &Value, op: Value) -> ToolResult {
    let mut args = args.clone();
    args["ops"] = json!([op]);
    preview_edit(conn, &args)
}

fn preview_edit<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let id = PhotoId(tools::i64_arg(args, "photo_id")?);
    // Vaulted photos are not editable, for the same reason they are not
    // viewable: they do not exist as far as an agent is concerned.
    let Some(photo) = tools::visible(conn.store(), id)? else {
        return Err(ToolError::Failed(format!("photo {} not found", id.0)));
    };
    let ops = args
        .get("ops")
        .ok_or_else(|| ToolError::Failed("missing argument: ops".into()))?;

    let draft = conn
        .editor()
        .preview(photo.id, ops)
        .map_err(ToolError::Failed)?;
    let shown = conn.present(&View::EditPreview {
        photo_id: id.0,
        preview_url: draft.url.clone(),
        ops: ops.clone(),
    });
    Ok(json!({
        "token": draft.token,
        "preview_url": draft.url,
        "width": draft.width,
        "height": draft.height,
        "source_photo_id": id.0,
        "ops": ops,
        "shown": shown,
        "saved": false,
        "generated": draft.generated,
        "note": if draft.generated {
            "a trained model generated this picture — tell the owner; nothing is saved yet: commit_edit keeps it (labelled as generated, for good), discard_edit throws it away"
        } else {
            "nothing is saved yet — commit_edit keeps it, discard_edit throws it away"
        },
    }))
}

fn commit_edit<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let token = tools::str_arg(args, "token")?;
    let committed = conn
        .editor()
        .commit(token, conn.agent())
        .map_err(ToolError::Failed)?;
    let photo = conn.store().get_photo(PhotoId(committed.photo_id))?;
    let shown = conn.present(&View::Photo {
        photo_id: committed.photo_id,
    });
    Ok(json!({
        "photo_id": committed.photo_id,
        "file_path": committed.file_path,
        "sensitivity_tier": photo.map(|p| p.sensitivity_tier),
        "shown": shown,
        "saved": true,
        "note": "saved as a new photo, recorded as derived from the original; the original is unchanged",
    }))
}

fn discard_edit<S: Library>(conn: &Connection<'_, S>, args: &Value) -> ToolResult {
    let token = tools::str_arg(args, "token")?;
    Ok(json!({ "discarded": conn.editor().discard(token) }))
}
