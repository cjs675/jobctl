BEGIN IMMEDIATE;
-- Waiting assignments have no run or attempt until the lead advances them.
ALTER TABLE tasks ADD COLUMN waiting_on TEXT;
CREATE TABLE deferred_runs (
    task_id INTEGER PRIMARY KEY REFERENCES tasks(id),
    options TEXT NOT NULL,
    target TEXT NOT NULL
) STRICT;
CREATE TABLE dependencies (
    task_id INTEGER NOT NULL REFERENCES tasks(id),
    parent INTEGER NOT NULL REFERENCES tasks(id),
    PRIMARY KEY(task_id,parent),
    CHECK(parent < task_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX by_parent ON dependencies(parent,task_id);
PRAGMA user_version=12;
COMMIT;
