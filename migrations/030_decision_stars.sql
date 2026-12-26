-- Projects a login starred on the Decisions view (REQ-DECIDE-013). `login` is
-- the sign-in's subject, so phone and desk agree and no login sees another's.
CREATE TABLE IF NOT EXISTS decision_stars (
    login TEXT NOT NULL,
    project TEXT NOT NULL,
    starred_at INTEGER NOT NULL,
    PRIMARY KEY (login, project)
);

-- Rows of one kind, newest first, without a sort (REQ-STORE-006).
CREATE INDEX IF NOT EXISTS idx_agent_data_kind_time ON agent_data(data_type, captured_at);
