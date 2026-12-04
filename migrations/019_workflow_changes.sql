-- Workflow changes approved in warte (REQ-WFPUSH-001, owner decision
-- 2026-12-03). An agent submits a signed commit as a git bundle; warte keeps
-- the bundle, the diff and the trust delta it computed, the owner's approval
-- bound to the SHA and the bundle digest, each single-use claim by the helper
-- (never the token itself), and the helper's hash-chained log.
CREATE TABLE wf_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent TEXT NOT NULL,
    repo TEXT NOT NULL,
    base_branch TEXT NOT NULL,
    base_sha TEXT NOT NULL,
    head_sha TEXT NOT NULL,
    bundle BLOB NOT NULL,
    bundle_digest TEXT NOT NULL,
    paths TEXT NOT NULL,
    delta TEXT NOT NULL,
    diff TEXT NOT NULL,
    -- submitted, approved, refused, pushed, merging, merged, returned
    state TEXT NOT NULL,
    reason TEXT,
    created_at INTEGER NOT NULL,
    approved_at INTEGER,
    approved_with TEXT,
    pushed_at INTEGER,
    pr INTEGER,
    merged_at INTEGER
);
CREATE INDEX wf_items_state ON wf_items(state);

CREATE TABLE wf_challenges (
    challenge TEXT PRIMARY KEY,
    item INTEGER NOT NULL,
    head_sha TEXT NOT NULL,
    bundle_digest TEXT NOT NULL,
    expires_at INTEGER NOT NULL,
    used INTEGER NOT NULL DEFAULT 0
);

-- The signature counter last seen per approval credential.
CREATE TABLE wf_credentials (
    id TEXT PRIMARY KEY,
    count INTEGER NOT NULL
);

-- One row per token warte minted for the second App. The token is never
-- stored: after a restart warte cannot revoke it, only raise the alarm.
CREATE TABLE wf_claims (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    item INTEGER NOT NULL,
    step TEXT NOT NULL,
    minted_at INTEGER NOT NULL,
    revoked_at INTEGER,
    -- helper, warte, or NULL while unconfirmed
    revoked_by TEXT,
    alarmed INTEGER NOT NULL DEFAULT 0,
    UNIQUE(item, step)
);

-- The helper's log, chained: hash = sha256(prev_hash || record).
CREATE TABLE wf_log (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    item INTEGER,
    prev_hash TEXT NOT NULL,
    hash TEXT NOT NULL,
    record TEXT NOT NULL,
    at INTEGER NOT NULL
);
