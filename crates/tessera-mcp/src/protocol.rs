//! Minimal JSON-RPC 2.0 / MCP plumbing over newline-delimited stdio.
//!
//! Hand-rolled on purpose: the MCP stdio transport is one JSON object per
//! line, and the handshake subset a read-only tool server needs (`initialize`,
//! `tools/list`, `tools/call`, `ping`) is small enough that a dependency-free
//! implementation is simpler to audit than an SDK — which matters for the
//! AGPL seam this crate sits on.

use std::io::{BufRead, Write};

use serde_json::{json, Value};

use tessera_core::{AlbumStore, BrainStore, CaptionStore, OcrStore, PhotoStore, VectorStore};

use crate::tools;

/// The MCP protocol revision this server speaks.
const PROTOCOL_VERSION: &str = "2024-11-05";

/// An MCP server over any store that offers the full read surface.
pub struct McpServer<S> {
    store: S,
}

impl<S> McpServer<S>
where
    S: PhotoStore + AlbumStore + CaptionStore + OcrStore + BrainStore + VectorStore,
{
    /// Create the server over `store`.
    pub fn new(store: S) -> Self {
        Self { store }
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
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                return Some(
                    error_response(Value::Null, -32700, &format!("parse error: {e}")).to_string(),
                )
            }
        };
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        // A message without an id is a notification: act silently, never reply.
        let id = id?;

        let response = match method {
            "initialize" => ok_response(id, self.initialize()),
            "ping" => ok_response(id, json!({})),
            "tools/list" => ok_response(id, json!({ "tools": tools::definitions() })),
            "tools/call" => self.tools_call(id, &params),
            other => error_response(id, -32601, &format!("method not found: {other}")),
        };
        Some(response.to_string())
    }

    fn initialize(&self) -> Value {
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": {
                "name": "tessera-mcp",
                "version": env!("CARGO_PKG_VERSION"),
            },
        })
    }

    fn tools_call(&self, id: Value, params: &Value) -> Value {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or(json!({}));
        match tools::call(&self.store, name, &args) {
            Ok(result) => ok_response(
                id,
                json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string_pretty(&result)
                            .unwrap_or_else(|_| result.to_string()),
                    }],
                    "isError": false,
                }),
            ),
            Err(tools::ToolError::UnknownTool) => {
                error_response(id, -32602, &format!("unknown tool: {name}"))
            }
            // Domain failures (bad id, no rollup, …) are tool results the
            // agent can read and recover from, not protocol errors.
            Err(tools::ToolError::Failed(message)) => ok_response(
                id,
                json!({
                    "content": [{ "type": "text", "text": message }],
                    "isError": true,
                }),
            ),
        }
    }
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
