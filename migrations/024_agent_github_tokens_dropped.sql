-- The operator drops an agent's live GitHub tokens on demand
-- (REQ-GHTOKEN-012): unix milliseconds of the last drop. No token issued at or
-- before it is handed out again, and the sweep revokes them on GitHub.
ALTER TABLE agent_github ADD COLUMN tokens_dropped_at INTEGER;
