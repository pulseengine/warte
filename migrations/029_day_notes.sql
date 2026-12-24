-- The briefing both ways (REQ-DAYNOTE-001..003). Rows are only ever added: a
-- correction is a new version, and the triggers refuse any change.
-- Every object is created only if it is missing: `warte schema-back` lets an
-- older version start on this database, and this file then runs again.
-- `by_agent` is NULL when the owner wrote the row from a signed-in page.
CREATE TABLE IF NOT EXISTS day_notes (
    version INTEGER PRIMARY KEY AUTOINCREMENT,
    lines TEXT NOT NULL,
    valid_h INTEGER NOT NULL,
    by_agent TEXT,
    at INTEGER NOT NULL,
    -- 1: went out without the owner's OK, because the setting allowed it then
    without_ok INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS day_goals (
    version INTEGER PRIMARY KEY AUTOINCREMENT,
    text TEXT NOT NULL,
    by_agent TEXT,
    at INTEGER NOT NULL
);
-- The owner's yes or no to one version, once.
CREATE TABLE IF NOT EXISTS day_verdicts (
    subject TEXT NOT NULL CHECK (subject IN ('note', 'goal')),
    version INTEGER NOT NULL,
    ok INTEGER NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY (subject, version)
);
CREATE TABLE IF NOT EXISTS week_rounds (
    round INTEGER PRIMARY KEY AUTOINCREMENT,
    asked TEXT NOT NULL,
    by_agent TEXT,
    at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS week_answers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    round INTEGER NOT NULL REFERENCES week_rounds(round),
    agent TEXT NOT NULL,
    answers TEXT NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS week_answers_round ON week_answers (round, agent, id);
-- which goal version an agent got from warte, one row per change
CREATE TABLE IF NOT EXISTS day_reads (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent TEXT NOT NULL,
    goal INTEGER NOT NULL,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS day_reads_agent ON day_reads (agent, id);
-- an agent's next release, as rivet counted it in its repository
CREATE TABLE IF NOT EXISTS day_releases (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent TEXT NOT NULL,
    release TEXT NOT NULL,
    ready INTEGER NOT NULL,
    total INTEGER NOT NULL,
    -- the project's own goal sentence for it; NULL when rivet has none
    goal TEXT,
    goal_reached INTEGER NOT NULL DEFAULT 0,
    at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS day_releases_agent ON day_releases (agent, id);
CREATE TRIGGER IF NOT EXISTS day_notes_keep BEFORE UPDATE ON day_notes BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_notes_stay BEFORE DELETE ON day_notes BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_goals_keep BEFORE UPDATE ON day_goals BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_goals_stay BEFORE DELETE ON day_goals BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_verdicts_keep BEFORE UPDATE ON day_verdicts BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_verdicts_stay BEFORE DELETE ON day_verdicts BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS week_rounds_keep BEFORE UPDATE ON week_rounds BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS week_rounds_stay BEFORE DELETE ON week_rounds BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS week_answers_keep BEFORE UPDATE ON week_answers BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS week_answers_stay BEFORE DELETE ON week_answers BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_notes_once BEFORE INSERT ON day_notes WHEN EXISTS (SELECT 1 FROM day_notes WHERE version = NEW.version) BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_goals_once BEFORE INSERT ON day_goals WHEN EXISTS (SELECT 1 FROM day_goals WHERE version = NEW.version) BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS week_rounds_once BEFORE INSERT ON week_rounds WHEN EXISTS (SELECT 1 FROM week_rounds WHERE round = NEW.round) BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS week_answers_once BEFORE INSERT ON week_answers WHEN EXISTS (SELECT 1 FROM week_answers WHERE id = NEW.id) BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
-- a second word on one version is dropped, as ON CONFLICT DO NOTHING would
CREATE TRIGGER IF NOT EXISTS day_verdicts_once BEFORE INSERT ON day_verdicts WHEN EXISTS (SELECT 1 FROM day_verdicts WHERE subject = NEW.subject AND version = NEW.version) BEGIN SELECT RAISE(IGNORE); END;
CREATE TRIGGER IF NOT EXISTS day_reads_keep BEFORE UPDATE ON day_reads BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_reads_stay BEFORE DELETE ON day_reads BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_reads_once BEFORE INSERT ON day_reads WHEN EXISTS (SELECT 1 FROM day_reads WHERE id = NEW.id) BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_releases_keep BEFORE UPDATE ON day_releases BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_releases_stay BEFORE DELETE ON day_releases BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
CREATE TRIGGER IF NOT EXISTS day_releases_once BEFORE INSERT ON day_releases WHEN EXISTS (SELECT 1 FROM day_releases WHERE id = NEW.id) BEGIN SELECT RAISE(ABORT, 'kept as written'); END;
