-- Wall displays the owner signed in (REQ-DISPLAY-001). The cookie itself is
-- never stored, only its SHA-256.
CREATE TABLE IF NOT EXISTS displays (
    id           TEXT PRIMARY KEY,
    key_hash     TEXT NOT NULL UNIQUE,
    name         TEXT NOT NULL,
    -- where it asked from
    address      TEXT NOT NULL,
    signed_in_by TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL,
    last_seen    INTEGER,
    withdrawn_at INTEGER
);
