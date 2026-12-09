-- Adversarial review lanes (REQ-LANE-001..005, owner decision 2026-12-09):
-- one cold review per release candidate, its findings, and what became of
-- them. warte never runs the agent; a deployment timer polls for lanes.
CREATE TABLE IF NOT EXISTS lanes (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    repo        TEXT NOT NULL,
    pr          INTEGER NOT NULL,
    head_sha    TEXT NOT NULL,
    head_ref    TEXT NOT NULL,
    base_ref    TEXT NOT NULL,
    -- queued, running, done, capped, read-only, skipped, withdrawn
    status      TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    started_at  INTEGER,
    ended_at    INTEGER,
    reported    INTEGER NOT NULL DEFAULT 0,
    model       TEXT,
    tokens      INTEGER,
    minutes     INTEGER,
    executions  TEXT
);
CREATE INDEX IF NOT EXISTS lanes_repo ON lanes (repo, id);
CREATE INDEX IF NOT EXISTS lanes_status ON lanes (status, id);

CREATE TABLE IF NOT EXISTS lane_findings (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    lane_id       INTEGER NOT NULL,
    repo          TEXT NOT NULL,
    severity      TEXT NOT NULL,
    class         TEXT NOT NULL,
    summary       TEXT NOT NULL,
    repro         TEXT NOT NULL,
    confidential  INTEGER NOT NULL,
    -- open, accepted, rejected, fixed, closed
    status        TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    accepted_at   INTEGER,
    fix_commit    TEXT,
    fix_test      TEXT,
    red_run       INTEGER,
    green_run     INTEGER,
    fixed_at      INTEGER,
    reopened      INTEGER NOT NULL DEFAULT 0,
    reopened_lane INTEGER
);
CREATE INDEX IF NOT EXISTS lane_findings_repo ON lane_findings (repo, status);

-- every change of a finding's state, and who made it
CREATE TABLE IF NOT EXISTS lane_finding_events (
    finding_id  INTEGER NOT NULL,
    at          INTEGER NOT NULL,
    from_status TEXT NOT NULL,
    to_status   TEXT NOT NULL,
    by          TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS lane_finding_events_id ON lane_finding_events (finding_id);

-- head commits whose changed files warte read (never twice for one head);
-- the rows of the last hour are the hourly file-check count
CREATE TABLE IF NOT EXISTS lane_heads (
    repo       TEXT NOT NULL,
    head_sha   TEXT NOT NULL,
    pr         INTEGER NOT NULL,
    bump       INTEGER NOT NULL,
    checked_at INTEGER NOT NULL,
    PRIMARY KEY (repo, head_sha)
);
CREATE INDEX IF NOT EXISTS lane_heads_at ON lane_heads (checked_at);

-- the lane runner's last poll, its heartbeat (one row)
CREATE TABLE IF NOT EXISTS lanes_runner (
    id        INTEGER PRIMARY KEY CHECK (id = 1),
    last_poll INTEGER NOT NULL
);

-- each verification of a fix's evidence (counted before any GitHub call);
-- the rows of the last hour are the fleet-wide hourly count
CREATE TABLE IF NOT EXISTS lane_fix_checks (
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS lane_fix_checks_at ON lane_fix_checks (at);
