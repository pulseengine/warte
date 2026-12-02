-- Per-agent read-only grant and every-repository scope (REQ-GHTOKEN-007,
-- owner decision 2026-12-01). read_only: the agent's tokens carry
-- contents:read and nothing else. all_account: the agent's tokens reach every
-- repository of that installation's account; set only on a read-only agent.
-- Both are set by the operator CLI on the host, never by an agent.
ALTER TABLE agent_github ADD COLUMN read_only INTEGER NOT NULL DEFAULT 0;
ALTER TABLE agent_github ADD COLUMN all_account TEXT;
