BEGIN IMMEDIATE;
-- A cursor is allocated in the same transaction as the source row. Wall clocks
-- can jump and both sources can produce multiple rows in the same millisecond.
CREATE TABLE timeline (
    id INTEGER PRIMARY KEY,
    event_id INTEGER REFERENCES events(id),
    log_id INTEGER REFERENCES turn_log(id),
    CHECK ((event_id IS NULL) != (log_id IS NULL))
) STRICT;
INSERT INTO timeline(event_id,log_id)
SELECT event_id,log_id FROM (
    SELECT id event_id,NULL log_id,round(unixepoch(created_at,'subsec')*1000) at_ms FROM events
    UNION ALL SELECT NULL,id,at_ms FROM turn_log
) ORDER BY at_ms,log_id,event_id;
CREATE TRIGGER timeline_event AFTER INSERT ON events BEGIN
    INSERT INTO timeline(event_id) VALUES(new.id);
END;
CREATE TRIGGER timeline_log AFTER INSERT ON turn_log BEGIN
    INSERT INTO timeline(log_id) VALUES(new.id);
END;
PRAGMA user_version=8;
COMMIT;
