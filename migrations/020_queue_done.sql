-- Items of My queue the owner marked done (REQ-PRREVIEW-004). An item stays
-- hidden while GitHub's updatedAt equals the one stored here; a new commit,
-- comment or review request moves updatedAt and the item returns.
CREATE TABLE IF NOT EXISTS queue_done (
    url TEXT PRIMARY KEY,
    updated_at TEXT NOT NULL,
    marked_at INTEGER NOT NULL,
    marked_by TEXT NOT NULL
);
