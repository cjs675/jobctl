BEGIN IMMEDIATE;
-- Preserve the backend of every existing run while widening the column constraint.
ALTER TABLE runs RENAME COLUMN backend TO previous_backend;
ALTER TABLE runs ADD COLUMN backend TEXT NOT NULL DEFAULT 'opencode'
    CHECK (backend IN ('opencode','agy','codex','claude','hermes','amp','pi','omp'));
UPDATE runs SET backend = previous_backend;
ALTER TABLE runs DROP COLUMN previous_backend;
PRAGMA user_version = 5;
COMMIT;
