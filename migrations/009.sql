BEGIN IMMEDIATE;
-- Tasks keep their original project and worker. Keep approved-only groups
-- visible, and update their counts in the same transaction as each transition.
CREATE TABLE workspace_counts (
    project TEXT NOT NULL, worker TEXT NOT NULL,
    open INTEGER NOT NULL, running INTEGER NOT NULL,
    blocked INTEGER NOT NULL, submitted INTEGER NOT NULL,
    PRIMARY KEY(project,worker)
) STRICT, WITHOUT ROWID;
INSERT INTO workspace_counts
SELECT project,worker,sum(state!='approved'),sum(state='running'),
       sum(state='blocked'),sum(state='submitted')
FROM tasks GROUP BY project,worker;
CREATE TRIGGER count_task AFTER INSERT ON tasks BEGIN
    INSERT INTO workspace_counts VALUES(new.project,new.worker,
        new.state!='approved',new.state='running',new.state='blocked',new.state='submitted')
    ON CONFLICT(project,worker) DO UPDATE SET
        open=open+excluded.open, running=running+excluded.running,
        blocked=blocked+excluded.blocked, submitted=submitted+excluded.submitted;
END;
CREATE TRIGGER count_transition AFTER UPDATE OF state ON tasks WHEN old.state!=new.state BEGIN
    UPDATE workspace_counts SET
        open=open+(new.state!='approved')-(old.state!='approved'),
        running=running+(new.state='running')-(old.state='running'),
        blocked=blocked+(new.state='blocked')-(old.state='blocked'),
        submitted=submitted+(new.state='submitted')-(old.state='submitted')
    WHERE project=new.project AND worker=new.worker;
END;

-- Receipts remain the durable record. Index only outstanding deliveries.
CREATE TABLE unread (
    recipient TEXT NOT NULL, event_id INTEGER NOT NULL REFERENCES events(id),
    PRIMARY KEY(recipient,event_id)
) STRICT, WITHOUT ROWID;
INSERT INTO unread SELECT recipient,id FROM events
WHERE NOT EXISTS (SELECT 1 FROM receipts WHERE event_id=events.id);
CREATE TRIGGER deliver AFTER INSERT ON events BEGIN
    INSERT INTO unread VALUES(new.recipient,new.id);
END;
CREATE TRIGGER acknowledge AFTER INSERT ON receipts BEGIN
    DELETE FROM unread WHERE recipient=(SELECT recipient FROM events WHERE id=new.event_id)
        AND event_id=new.event_id;
END;

-- Preserve global cursors, including gaps in a project's stream.
ALTER TABLE timeline ADD COLUMN project TEXT;
UPDATE timeline SET project=(SELECT project FROM tasks WHERE id=coalesce(
    (SELECT task_id FROM events WHERE id=timeline.event_id),
    (SELECT task_id FROM turn_log WHERE id=timeline.log_id)));
CREATE INDEX project_timeline ON timeline(project,id);
DROP TRIGGER timeline_event;
DROP TRIGGER timeline_log;
CREATE TRIGGER timeline_event AFTER INSERT ON events BEGIN
    INSERT INTO timeline(event_id,project) SELECT new.id,project FROM tasks WHERE id=new.task_id;
END;
CREATE TRIGGER timeline_log AFTER INSERT ON turn_log BEGIN
    INSERT INTO timeline(log_id,project) SELECT new.id,project FROM tasks WHERE id=new.task_id;
END;
CREATE INDEX open_tasks ON tasks(id) WHERE state!='approved';
CREATE INDEX queued_attempts ON attempts(queued_ms);
CREATE INDEX attempt_signals ON turn_log(attempt,phase,at_ms);
PRAGMA user_version=9;
COMMIT;
