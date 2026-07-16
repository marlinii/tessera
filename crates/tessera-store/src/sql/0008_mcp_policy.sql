-- Agent policy (spec §8): per-agent tool grants + the audit log.
--
-- `mcp_grant` holds explicit allow/deny rules; a missing row means "use the
-- tool's built-in default". `mcp_audit` records every tool call an agent
-- makes — allowed or denied — so the owner can always answer "what has this
-- agent seen?".

CREATE TABLE mcp_grant (
    agent      TEXT    NOT NULL,
    tool       TEXT    NOT NULL,
    allowed    INTEGER NOT NULL CHECK (allowed IN (0, 1)),
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (agent, tool)
) WITHOUT ROWID;

CREATE TABLE mcp_audit (
    id         INTEGER PRIMARY KEY,
    agent      TEXT    NOT NULL,
    tool       TEXT    NOT NULL,
    args_json  TEXT    NOT NULL,
    allowed    INTEGER NOT NULL CHECK (allowed IN (0, 1)),
    ok         INTEGER NOT NULL CHECK (ok IN (0, 1)),
    created_at INTEGER NOT NULL
);

CREATE INDEX idx_mcp_audit_time ON mcp_audit (created_at DESC, id DESC);
