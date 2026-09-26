//! Agent policy — per-agent tool grants and the audit log (spec §8, §9).
//!
//! Every MCP tool is independently grantable **per connected agent**, and
//! every call is audited. This is trust infrastructure, not AI: it lives in
//! the open core so the code enforcing what an agent may see is inspectable.

use serde::Serialize;

use crate::error::Result;
use crate::model::Timestamp;

/// One audited tool call.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct AuditEntry {
    /// Row id (monotonic).
    pub id: i64,
    /// The agent that called.
    pub agent: String,
    /// The tool called.
    pub tool: String,
    /// The call's arguments, as JSON.
    pub args_json: String,
    /// Whether policy allowed the call.
    pub allowed: bool,
    /// Whether the tool ran without error (always `false` when denied).
    pub ok: bool,
    /// When the call happened.
    pub created_at: Timestamp,
}

/// An explicit per-agent tool rule.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Grant {
    /// The agent the rule applies to.
    pub agent: String,
    /// The tool the rule covers.
    pub tool: String,
    /// Allow (`true`) or deny (`false`).
    pub allowed: bool,
}

/// An agent the library has heard from, and what it has been doing.
///
/// The owner's view of "who is talking to my library": how much, how
/// recently, how often refused, and whether they have set any rules for it.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct AgentSummary {
    /// The agent's name, as it identified itself.
    pub agent: String,
    /// Calls it has made.
    pub calls: u64,
    /// How many of those were refused by policy.
    pub denied: u64,
    /// When it was last heard from.
    pub last_seen: Option<Timestamp>,
    /// How many explicit rules the owner has set for it.
    pub rules: u64,
}

/// The rule that lets one agent see into one vault (spec §9.1).
///
/// Vaulted photos are hidden from every agent by default; the owner can grant
/// one named agent visibility into one vault. It is stored as a grant like
/// any tool's — the same table, the same audit, the same "clear everything
/// for this agent" — under a name no tool can have. Absent means denied, and
/// it only ever reaches photos while their vault is unlocked: the lock
/// decides for agents as it does for the owner.
pub fn vault_grant(vault: crate::model::VaultId) -> String {
    format!("{VAULT_GRANT_PREFIX}{}", vault.0)
}

/// What every [`vault_grant`] name starts with.
pub const VAULT_GRANT_PREFIX: &str = "vault:";

/// Storage for agent grants and the audit trail. Explicit rules override each
/// tool's built-in default; absence of a rule means "use the default".
pub trait PolicyStore {
    /// Set (or replace) an explicit allow/deny rule for `agent` × `tool`.
    fn set_grant(&self, agent: &str, tool: &str, allowed: bool) -> Result<()>;

    /// Remove an explicit rule, returning the pair to the tool's default.
    fn clear_grant(&self, agent: &str, tool: &str) -> Result<()>;

    /// The explicit rule for `agent` × `tool`, if one exists.
    fn grant_for(&self, agent: &str, tool: &str) -> Result<Option<bool>>;

    /// All explicit rules for an agent, ordered by tool.
    fn list_grants(&self, agent: &str) -> Result<Vec<Grant>>;

    /// Append an audit entry for a tool call.
    fn record_audit(
        &self,
        agent: &str,
        tool: &str,
        args_json: &str,
        allowed: bool,
        ok: bool,
    ) -> Result<()>;

    /// The most recent audit entries, newest first.
    fn recent_audit(&self, limit: usize) -> Result<Vec<AuditEntry>>;

    /// The most recent audit entries for one agent, newest first.
    fn audit_for(&self, agent: &str, limit: usize) -> Result<Vec<AuditEntry>>;

    /// Every agent that has called or has rules set, busiest first.
    fn list_agents(&self) -> Result<Vec<AgentSummary>>;

    /// Drop every explicit rule for an agent, returning it to the defaults.
    /// Returns how many rules were removed.
    fn clear_agent_grants(&self, agent: &str) -> Result<u64>;
}
