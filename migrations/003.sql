BEGIN IMMEDIATE;
ALTER TABLE runs ADD COLUMN backend TEXT NOT NULL DEFAULT 'opencode'
    CHECK (backend IN ('opencode','agy','codex'));
PRAGMA user_version = 3;
COMMIT;
