-- A follow-up message that should be sent to a session at a future time, e.g.
-- once a coding agent's quota resets. Stored server side so it fires even when
-- no browser is open. At most one per session.
CREATE TABLE scheduled_follow_ups (
    session_id           BLOB PRIMARY KEY NOT NULL,
    prompt               TEXT NOT NULL,
    executor_profile_id  TEXT NOT NULL, -- JSON-encoded ExecutorProfileId
    scheduled_for        TEXT NOT NULL, -- UTC timestamp
    last_error           TEXT,          -- set when the send was attempted and failed
    created_at           TEXT NOT NULL DEFAULT (datetime('now', 'subsec')),
    FOREIGN KEY (session_id) REFERENCES sessions(id) ON DELETE CASCADE
);

CREATE INDEX idx_scheduled_follow_ups_due ON scheduled_follow_ups (scheduled_for);
