-- Owner actions v3 (REQ-OWNERACT-007, -008): the state of each open item,
-- the last answer for each distinct condition, and which notice windows
-- were sent, so a window is never sent twice.
CREATE TABLE IF NOT EXISTS owner_action_state (
    id         TEXT PRIMARY KEY,
    -- ready, blocked or stale
    state      TEXT NOT NULL,
    -- blocked: the first condition that does not hold; stale: why
    waiting_on TEXT,
    checked_at INTEGER NOT NULL,
    -- when the item entered this state
    since      INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS owner_action_conditions (
    cond       TEXT PRIMARY KEY,
    -- 1 holds, 0 does not, NULL unknown
    holds      INTEGER,
    checked_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS owner_action_notices (
    window_start INTEGER PRIMARY KEY,
    ready_count  INTEGER NOT NULL,
    sent_at      INTEGER NOT NULL
);
