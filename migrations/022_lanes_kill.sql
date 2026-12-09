-- The adversarial lanes' 4-week kill flag (REQ-LANE-007): one row per
-- 4-week window since the first lane ended, written when warte posts the
-- owner decision for it, so a window is never posted twice.
CREATE TABLE IF NOT EXISTS lane_kill_flags (
    period    INTEGER PRIMARY KEY,
    posted_at INTEGER NOT NULL
);
