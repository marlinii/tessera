//! Minimal JSON-RPC 2.0 / MCP plumbing over newline-delimited stdio.
//!
//! Hand-rolled on purpose: the MCP stdio transport is one JSON object per
//! line, and the handshake subset a read-only tool server needs (`initialize`,
//! `tools/list`, `tools/call`, `ping`) is small enough that a dependency-free
//! implementation is simpler to audit than an SDK — which matters for the
//! AGPL seam this crate sits on.
//!
//! Every `tools/call` passes through the **permission engine** (spec §8):
//! the connected agent's explicit grants override each tool's default, denied
//! calls come back as agent-readable errors, and every call — allowed or
//! denied — lands in the audit log.

use std::io::{BufRead, Write};

use serde_json::{json, Value};

use tessera_core::{
    AlbumStore, AppearanceStore, BrainStore, CaptionStore, FaceStore, OcrStore, PhotoStore,
    PolicyStore, TagStore, VectorStore,
};

use crate::resources;
use crate::tools;

/// The MCP protocol revision this server speaks.
const PROTOCOL_VERSION: &str = "2024-11-05";

/// An MCP server over any store that offers the full read surface, connected
/// as a named agent whose grants and audit trail are tracked per spec §8.
pub struct McpServer<S> {
    store: S,
    agent: String,
}

impl<S> McpServer<S>
where
    S: PhotoStore
        + AlbumStore
        + CaptionStore
        + OcrStore
        + BrainStore
        + VectorStore
        + PolicyStore
        + FaceStore
        + TagStore
        + AppearanceStore,
{
    /// Create the server over `store` for the default agent identity.
    pub fn new(store: S) -> Self {
        Self::with_agent(store, "default")
    }

    /// Create the server over `store`, connected as `agent`.
    pub fn with_agent(store: S, agent: impl Into<String>) -> Self {
        Self {
            store,
            agent: agent.into(),
        }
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
            "tools/list" => self.tools_list(id),
            "tools/call" => self.tools_call(id, &params),
            "resources/list" => self.resources_list(id),
            "resources/read" => self.resources_read(id, &params),
            other => error_response(id, -32601, &format!("method not found: {other}")),
        };
        Some(response.to_string())
    }

    fn initialize(&self) -> Value {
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
    fn granted(&self, tool: &str) -> tessera_core::Result<bool> {
        Ok(self
            .store
            .grant_for(&self.agent, tool)?
            .unwrap_or_else(|| tools::default_granted(tool)))
    }

    /// Effective permission for a resource URI (grants are keyed by the URI,
    /// so the owner can grant `memory://people` to one agent and not another).
    fn resource_granted(&self, uri: &str) -> tessera_core::Result<bool> {
        Ok(self
            .store
            .grant_for(&self.agent, uri)?
            .unwrap_or_else(|| resources::default_granted(uri)))
    }

    /// The agent sees only the resources it may read.
    fn resources_list(&self, id: Value) -> Value {
        let visible: Vec<Value> = resources::catalog(&self.store)
            .into_iter()
            .filter(|r| {
                let uri = r["uri"].as_str().unwrap_or("");
                self.resource_granted(uri).unwrap_or(false)
            })
            .collect();
        ok_response(id, json!({ "resources": visible }))
    }

    /// Read a resource through the same policy + audit path as a tool call.
    fn resources_read(&self, id: Value, params: &Value) -> Value {
        let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
        let allowed = match self.resource_granted(uri) {
            Ok(a) => a,
            Err(e) => return error_response(id, -32603, &format!("policy check failed: {e}")),
        };
        let args_json = json!({ "uri": uri }).to_string();
        if !allowed {
            let _ = self
                .store
                .record_audit(&self.agent, uri, &args_json, false, false);
            return error_response(
                id,
                -32002,
                &format!(
                    "permission denied: resource {uri} is not granted to agent {}",
                    self.agent
                ),
            );
        }
        let outcome = resources::read(&self.store, uri);
        let _ = self
            .store
            .record_audit(&self.agent, uri, &args_json, true, outcome.is_ok());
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
    fn tools_list(&self, id: Value) -> Value {
        let all = tools::definitions();
        let visible: Vec<Value> = all
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| {
                let name = t["name"].as_str().unwrap_or("");
                self.granted(name).unwrap_or(false)
            })
            .cloned()
            .collect();
        ok_response(id, json!({ "tools": visible }))
    }

    fn tools_call(&self, id: Value, params: &Value) -> Value {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or(json!({}));
        // Only real tools reach policy + audit; unknown names are a protocol error.
        if !is_known_tool(name) {
            return error_response(id, -32602, &format!("unknown tool: {name}"));
        }

        let allowed = match self.granted(name) {
            Ok(a) => a,
            Err(e) => return error_response(id, -32603, &format!("policy check failed: {e}")),
        };
        let args_json = args.to_string();
        if !allowed {
            let _ = self
                .store
                .record_audit(&self.agent, name, &args_json, false, false);
            return ok_response(
                id,
                json!({
                    "content": [{
                        "type": "text",
                        "text": format!(
                            "permission denied: tool {name} is not granted to agent {}",
                            self.agent
                        ),
                    }],
                    "isError": true,
                }),
            );
        }

        let outcome = tools::call(&self.store, &self.agent, name, &args);
        let _ = self
            .store
            .record_audit(&self.agent, name, &args_json, true, outcome.is_ok());
        match outcome {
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
