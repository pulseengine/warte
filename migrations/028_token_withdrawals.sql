-- REQ-TOKREVOKE-001: who withdrew which agent's tokens and when. The list the
-- server checks is a file beside the database; this is the record of it.
CREATE TABLE IF NOT EXISTS token_withdrawals (
    agent TEXT NOT NULL,
    at INTEGER NOT NULL,
    by_whom TEXT NOT NULL,
    PRIMARY KEY (agent, at)
);
-- when this database was last in use, to notice an older copy at the start
CREATE TABLE IF NOT EXISTS token_clock (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    alive_at INTEGER NOT NULL
);
