BEGIN IMMEDIATE;
CREATE TABLE tasks (
    id INTEGER PRIMARY KEY,
    project TEXT NOT NULL,
    lead TEXT NOT NULL,
    worker TEXT NOT NULL,
    title TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('assigned','running','blocked','submitted','approved'))
) STRICT;
CREATE INDEX by_project ON tasks(project, id);

CREATE TABLE events (
    id INTEGER PRIMARY KEY,
    task_id INTEGER NOT NULL REFERENCES tasks(id),
    kind TEXT NOT NULL,
    sender TEXT NOT NULL,
    recipient TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
) STRICT;
CREATE INDEX by_task ON events(task_id,id);
CREATE TABLE receipts (
    event_id INTEGER PRIMARY KEY REFERENCES events(id)
) STRICT;
CREATE INDEX by_recipient ON events(recipient,id);

CREATE VIRTUAL TABLE memory USING fts5(body,content='events',content_rowid='id');
CREATE TRIGGER index_event AFTER INSERT ON events BEGIN
    INSERT INTO memory(rowid,body) VALUES(new.id,new.body);
END;
PRAGMA user_version = 1;
COMMIT;
