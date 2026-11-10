//! Minimal JSON-RPC 2.0 / MCP plumbing, independent of transport.
//!
//! Hand-rolled on purpose: the handshake subset a library server needs
//! (`initialize`, `tools/list`, `tools/call`, `resources/*`, `ping`) is small
//! enough that a dependency-free implementation is simpler to audit than an
//! SDK — which matters for the AGPL seam this crate sits on.
//!
//! [`dispatch`] is the whole protocol: JSON in, JSON out, no I/O. The stdio
//! transport ([`McpServer::serve`]) wraps it in newline framing; the daemon
//! wraps the same function in streamable HTTP (spec §8). Both therefore share
//! one permission engine: every `tools/call` checks the connected agent's
//! grants, denied calls come back as agent-readable errors, and every call —
//! allowed or denied — lands in the audit log.

use std::io::{BufRead, Write};

use serde_json::{json, Value};

use tessera_core::PolicyStore;

use crate::present::Presenter;
use crate::resources;
use crate::tools;
use crate::{Connection, Library};

/// The MCP protocol revision this server speaks. `2025-03-26` is the revision
/// that introduced the streamable HTTP transport the daemon serves, and it
/// permits JSON-RPC batches — which [`dispatch`] handles on every transport.
pub const PROTOCOL_VERSION: &str = "2025-03-26";

/// An MCP server over any store that offers the full read surface, connected
/// as a named agent whose grants and audit trail are tracked per spec §8.
pub struct McpServer<S> {
    store: S,
    agent: String,
    screen: Box<dyn Presenter + Send + Sync>,
}

impl<S: Library> McpServer<S> {
    /// Create the server over `store` for the default agent identity.
    pub fn new(store: S) -> Self {
        Self::with_agent(store, "default")
    }

    /// Create the server over `store`, connected as `agent`.
    pub fn with_agent(store: S, agent: impl Into<String>) -> Self {
        Self {
            store,
            agent: agent.into(),
            screen: Box::new(crate::NoScreen),
        }
    }

    /// Attach a screen the presentation tools (spec §8.3) can drive. Without
    /// one they still answer — with `shown: false` — so a headless harness
    /// describes what it found instead of pointing at it.
    pub fn with_screen(mut self, screen: Box<dyn Presenter + Send + Sync>) -> Self {
        self.screen = screen;
        self
    }

    /// The underlying store (e.g. to adjust grants or read the audit log).
    pub fn store(&self) -> &S {
        &self.store
    }

    /// Serve newline-delimited JSON-RPC until `reader` closes (the stdio
    /// transport). Notifications produce no output; every request gets a line.
    pub fn serve(&self, reader: impl BufRead, mut writer: impl Write) -> std::io::Result<()> {
        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            if let Some(response) = self.handle_line(&line) {
                writer.write_all(response.as_bytes())?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
        }
        Ok(())
    }

    /// Handle one JSON-RPC message; `None` for notifications (no `id`).
    pub fn handle_line(&self, line: &str) -> Option<String> {
        let parsed: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return Some(
                    error_response(Value::Null, -32700, &format!("parse error: {e}")).to_string(),
                )
            }
        };
        let conn = Connection::new(&self.store, &self.agent).with_screen(self.screen.as_ref());
        dispatch(&conn, &parsed).map(|v| v.to_string())
    }
}

/// Handle one parsed JSON-RPC message (or batch) as `agent`.
///
/// Returns the response value, or `None` when there is nothing to say — a
/// notification, or a batch of nothing but notifications. Transport-free by
/// design: stdio frames the result in a line, HTTP puts it in a body.
pub fn dispatch<S: Library>(conn: &Connection<'_, S>, message: &Value) -> Option<Value> {
    // A batch is an array of messages (allowed by protocol revision
    // 2025-03-26); responses come back as an array, notifications silently.
    if let Some(batch) = message.as_array() {
        if batch.is_empty() {
            return Some(error_response(
                Value::Null,
                -32600,
                "invalid request: empty batch",
            ));
        }
        let responses: Vec<Value> = batch.iter().filter_map(|m| dispatch_one(conn, m)).collect();
        return (!responses.is_empty()).then_some(Value::Array(responses));
    }
    dispatch_one(conn, message)
}

fn dispatch_one<S: Library>(conn: &Connection<'_, S>, message: &Value) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);

    // A message without an id is a notification: act silently, never reply.
    let id = id?;

    Some(match method {
        "initialize" => ok_response(id, initialize()),
        "ping" => ok_response(id, json!({})),
        "tools/list" => tools_list(conn, id),
        "tools/call" => tools_call(conn, id, &params),
        "resources/list" => resources_list(conn, id),
        "resources/read" => resources_read(conn, id, &params),
        other => error_response(id, -32601, &format!("method not found: {other}")),
    })
}

fn initialize() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "listChanged": false },
        },
        "serverInfo": {
            "name": "tessera-mcp",
            "version": env!("CARGO_PKG_VERSION"),
        },
    })
}

/// Effective permission for this agent × tool: an explicit rule wins,
/// otherwise the tool's default applies.
pub(crate) fn granted<S: PolicyStore>(
    store: &S,
    agent: &str,
    tool: &str,
) -> tessera_core::Result<bool> {
    Ok(store
        .grant_for(agent, tool)?
        .unwrap_or_else(|| tools::default_granted(tool)))
}

/// Effective permission for a resource URI (grants are keyed by the URI, so
/// the owner can grant `memory://people` to one agent and not another).
fn resource_granted<S: PolicyStore>(
    store: &S,
    agent: &str,
    uri: &str,
) -> tessera_core::Result<bool> {
    Ok(store
        .grant_for(agent, uri)?
        .unwrap_or_else(|| resources::default_granted(uri)))
}

/// The agent sees only the resources it may read.
fn resources_list<S: Library>(conn: &Connection<'_, S>, id: Value) -> Value {
    let (store, agent) = (conn.store(), conn.agent());
    let visible: Vec<Value> = resources::catalog(store)
        .into_iter()
        .filter(|r| {
            let uri = r["uri"].as_str().unwrap_or("");
            resource_granted(store, agent, uri).unwrap_or(false)
        })
        .collect();
    ok_response(id, json!({ "resources": visible }))
}

/// Read a resource through the same policy + audit path as a tool call.
fn resources_read<S: Library>(conn: &Connection<'_, S>, id: Value, params: &Value) -> Value {
    let (store, agent) = (conn.store(), conn.agent());
    let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
    let allowed = match resource_granted(store, agent, uri) {
        Ok(a) => a,
        Err(e) => return error_response(id, -32603, &format!("policy check failed: {e}")),
    };
    let args_json = json!({ "uri": uri }).to_string();
    if !allowed {
        let _ = store.record_audit(agent, uri, &args_json, false, false);
        return error_response(
            id,
            -32002,
            &format!("permission denied: resource {uri} is not granted to agent {agent}"),
        );
    }
    let outcome = resources::read(store, uri);
    let _ = store.record_audit(agent, uri, &args_json, true, outcome.is_ok());
    match outcome {
        Ok(content) => ok_response(
            id,
            json!({
                "contents": [{
                    "uri": uri,
                    "mimeType": "application/json",
                    "text": serde_json::to_string_pretty(&content)
                        .unwrap_or_else(|_| content.to_string()),
                }],
            }),
        ),
        Err(tools::ToolError::UnknownTool) => {
            error_response(id, -32002, &format!("unknown resource: {uri}"))
        }
        Err(tools::ToolError::Failed(message)) => {
            error_response(id, -32002, &format!("resource {uri}: {message}"))
        }
    }
}

/// The agent sees only the tools it may call.
fn tools_list<S: Library>(conn: &Connection<'_, S>, id: Value) -> Value {
    let (store, agent) = (conn.store(), conn.agent());
    let all = tools::definitions();
    let visible: Vec<Value> = all
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| {
            let name = t["name"].as_str().unwrap_or("");
            granted(store, agent, name).unwrap_or(false)
        })
        .cloned()
        .collect();
    ok_response(id, json!({ "tools": visible }))
}

fn tools_call<S: Library>(conn: &Connection<'_, S>, id: Value, params: &Value) -> Value {
    let (store, agent) = (conn.store(), conn.agent());
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));
    // Only real tools reach policy + audit; unknown names are a protocol error.
    if !is_known_tool(name) {
        return error_response(id, -32602, &format!("unknown tool: {name}"));
    }

    let allowed = match granted(store, agent, name) {
        Ok(a) => a,
        Err(e) => return error_response(id, -32603, &format!("policy check failed: {e}")),
    };
    let args_json = args.to_string();
    if !allowed {
        let _ = store.record_audit(agent, name, &args_json, false, false);
        return ok_response(
            id,
            json!({
                "content": [{
                    "type": "text",
                    "text": format!(
                        "permission denied: tool {name} is not granted to agent {agent}"
                    ),
                }],
                "isError": true,
            }),
        );
    }

    let outcome = tools::call(conn, name, &args);
    let _ = store.record_audit(agent, name, &args_json, true, outcome.is_ok());
    match outcome {
        Ok(mut result) => {
            // A tool that hands back a picture puts it under IMAGE_KEY; it
            // goes out as MCP image content, beside the rest as text.
            let image = result.as_object_mut().and_then(|o| o.remove(IMAGE_KEY));
            let mut content = vec![json!({
                "type": "text",
                "text": serde_json::to_string_pretty(&result)
                    .unwrap_or_else(|_| result.to_string()),
            })];
            if let Some(image) = image {
                content.push(json!({
                    "type": "image",
                    "data": image["data"],
                    "mimeType": image["mimeType"],
                }));
            }
            ok_response(id, json!({ "content": content, "isError": false }))
        }
        Err(tools::ToolError::UnknownTool) => {
            error_response(id, -32602, &format!("unknown tool: {name}"))
        }
        // Domain failures (bad id, no rollup, …) are tool results the agent
        // can read and recover from, not protocol errors.
        Err(tools::ToolError::Failed(message)) => ok_response(
            id,
            json!({
                "content": [{ "type": "text", "text": message }],
                "isError": true,
            }),
        ),
    }
}

/// Whether `name` is a tool this server ships (independent of grants).
fn is_known_tool(name: &str) -> bool {
    tools::definitions()
        .as_array()
        .into_iter()
        .flatten()
        .any(|t| t["name"].as_str() == Some(name))
}

fn ok_response(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

/// Where a tool's result carries a picture: `{ "mimeType", "data" }`, the
/// data base64. Taken out of the text and sent as MCP image content.
pub(crate) const IMAGE_KEY: &str = "$image";

/// Standard base64, padded — what MCP image content carries.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod base64_tests {
    #[test]
    fn pads_like_everyone_else() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
    }
}
