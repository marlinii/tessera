//! SQLite implementation of [`PolicyStore`] — agent grants and the audit log.

use rusqlite::{params, OptionalExtension};
use tessera_core::{AgentSummary, AuditEntry, Error, Grant, PolicyStore, Result, Timestamp};

use crate::sqlite::SqliteStore;

impl PolicyStore for SqliteStore {
    fn set_grant(&self, agent: &str, tool: &str, allowed: bool) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO mcp_grant (agent, tool, allowed, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![agent, tool, allowed as i64, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn clear_grant(&self, agent: &str, tool: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "DELETE FROM mcp_grant WHERE agent = ?1 AND tool = ?2",
            params![agent, tool],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn grant_for(&self, agent: &str, tool: &str) -> Result<Option<bool>> {
        let conn = self.lock();
        conn.query_row(
            "SELECT allowed FROM mcp_grant WHERE agent = ?1 AND tool = ?2",
            params![agent, tool],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .map_err(Error::storage)
        .map(|v| v.map(|n| n != 0))
    }

    fn list_grants(&self, agent: &str) -> Result<Vec<Grant>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT tool, allowed FROM mcp_grant WHERE agent = ?1 ORDER BY tool")
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([agent], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            let (tool, allowed) = r.map_err(Error::storage)?;
            out.push(Grant {
                agent: agent.to_string(),
                tool,
                allowed: allowed != 0,
            });
        }
        Ok(out)
    }

    fn record_audit(
        &self,
        agent: &str,
        tool: &str,
        args_json: &str,
        allowed: bool,
        ok: bool,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO mcp_audit (agent, tool, args_json, allowed, ok, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                agent,
                tool,
                args_json,
                allowed as i64,
                ok as i64,
                Timestamp::now().0
            ],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    fn recent_audit(&self, limit: usize) -> Result<Vec<AuditEntry>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, agent, tool, args_json, allowed, ok, created_at
                 FROM mcp_audit ORDER BY created_at DESC, id DESC LIMIT ?1",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([limit as i64], map_audit)
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }

    fn audit_for(&self, agent: &str, limit: usize) -> Result<Vec<AuditEntry>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, agent, tool, args_json, allowed, ok, created_at
                 FROM mcp_audit WHERE agent = ?1
                 ORDER BY created_at DESC, id DESC LIMIT ?2",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map(params![agent, limit as i64], map_audit)
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }

    fn list_agents(&self) -> Result<Vec<AgentSummary>> {
        let conn = self.lock();
        // Agents are whoever has called *or* has rules set: an agent the
        // owner pre-authorized but that has never connected still belongs in
        // the list, and so does one that only ever got refused.
        let mut stmt = conn
            .prepare(
                "SELECT agent,
                        SUM(calls) AS calls,
                        SUM(denied) AS denied,
                        MAX(last_seen) AS last_seen,
                        SUM(rules) AS rules
                 FROM (
                     SELECT agent,
                            COUNT(*) AS calls,
                            SUM(CASE WHEN allowed = 0 THEN 1 ELSE 0 END) AS denied,
                            MAX(created_at) AS last_seen,
                            0 AS rules
                     FROM mcp_audit GROUP BY agent
                     UNION ALL
                     SELECT agent, 0, 0, NULL, COUNT(*) FROM mcp_grant GROUP BY agent
                 )
                 GROUP BY agent
                 ORDER BY calls DESC, agent",
            )
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(AgentSummary {
                    agent: r.get(0)?,
                    calls: r.get::<_, i64>(1)? as u64,
                    denied: r.get::<_, i64>(2)? as u64,
                    last_seen: r.get::<_, Option<i64>>(3)?.map(Timestamp),
                    rules: r.get::<_, i64>(4)? as u64,
                })
            })
            .map_err(Error::storage)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(Error::storage)?);
        }
        Ok(out)
    }

    fn clear_agent_grants(&self, agent: &str) -> Result<u64> {
        let conn = self.lock();
        let removed = conn
            .execute("DELETE FROM mcp_grant WHERE agent = ?1", [agent])
            .map_err(Error::storage)?;
        Ok(removed as u64)
    }
}

fn map_audit(row: &rusqlite::Row) -> rusqlite::Result<AuditEntry> {
    Ok(AuditEntry {
        id: row.get(0)?,
        agent: row.get(1)?,
        tool: row.get(2)?,
        args_json: row.get(3)?,
        allowed: row.get::<_, i64>(4)? != 0,
        ok: row.get::<_, i64>(5)? != 0,
        created_at: Timestamp(row.get(6)?),
    })
}

/// Each agent's own sign-in for MCP over HTTP — kept as a hash of its
/// token, never the token (migration 0033).
impl SqliteStore {
    /// Give `agent` a sign-in: the hash of its new token, replacing any
    /// it had.
    pub fn issue_agent_token(&self, agent: &str, token_hash: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR REPLACE INTO agent_token (agent, token_hash, created_at)
             VALUES (?1, ?2, ?3)",
            rusqlite::params![agent, token_hash, Timestamp::now().0],
        )
        .map_err(Error::storage)?;
        Ok(())
    }

    /// Take `agent`'s sign-in away. Whether it had one.
    pub fn revoke_agent_token(&self, agent: &str) -> Result<bool> {
        let conn = self.lock();
        conn.execute("DELETE FROM agent_token WHERE agent = ?1", [agent])
            .map(|n| n > 0)
            .map_err(Error::storage)
    }

    /// Every agent with a sign-in: its name, its token's hash, and when the
    /// token was made.
    pub fn agent_tokens(&self) -> Result<Vec<(String, String, Timestamp)>> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT agent, token_hash, created_at FROM agent_token ORDER BY agent")
            .map_err(Error::storage)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, Timestamp(r.get(2)?))))
            .map_err(Error::storage)?;
        rows.collect::<rusqlite::Result<_>>()
            .map_err(Error::storage)
    }
}
