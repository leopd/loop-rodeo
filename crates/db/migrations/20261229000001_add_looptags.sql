-- Looptags (docs/design/looptags.md): named, file-defined orchestration
-- attached to a card. The definitions live on disk; these tables hold what is
-- attached where, what happened, and messages waiting for the main agent.

-- The looptags attached to a card, as an ordered list. `position` is the
-- card order every hook acts in; the operator and agents can change it.
CREATE TABLE task_looptags (
    id            BLOB PRIMARY KEY NOT NULL,
    task_id       BLOB NOT NULL,
    name          TEXT NOT NULL,
    position      INTEGER NOT NULL,
    -- Firings since this looptag was attached; capped by the definition.
    firings       INTEGER NOT NULL DEFAULT 0,
    -- Set when a "once per operator message" hook has fired, cleared when the
    -- operator next sends the main agent a message.
    rested        BOOLEAN NOT NULL DEFAULT FALSE,
    last_fired_at TEXT,
    -- Session that attached it; NULL means the operator.
    attached_by_session_id BLOB,
    created_at    TEXT NOT NULL DEFAULT (datetime('now', 'subsec')),
    FOREIGN KEY (task_id) REFERENCES tasks(id) ON DELETE CASCADE,
    UNIQUE (task_id, name)
);

CREATE INDEX idx_task_looptags_task ON task_looptags (task_id, position);

-- A session started by a looptag (a looptag agent). Main sessions have NULL.
-- The attachment id is kept without a foreign key so the session stays marked
-- as a looptag agent after the looptag is detached.
ALTER TABLE sessions ADD COLUMN looptag_name TEXT;
ALTER TABLE sessions ADD COLUMN looptag_attachment_id BLOB;

-- The record of everything looptags did on a card: attach, detach, move,
-- firings (with gate output and the prompt as delivered), messages, stops,
-- caps. `detail` is JSON whose shape depends on `kind`.
CREATE TABLE looptag_events (
    id                BLOB PRIMARY KEY NOT NULL,
    task_id           BLOB NOT NULL,
    kind              TEXT NOT NULL,
    looptag_name      TEXT,
    -- The session that caused the event; NULL means the operator or LR itself.
    actor_session_id  BLOB,
    -- The looptag agent session a firing started, when there is one.
    session_id        BLOB,
    detail            TEXT NOT NULL DEFAULT '{}',
    created_at        TEXT NOT NULL DEFAULT (datetime('now', 'subsec')),
    FOREIGN KEY (task_id) REFERENCES tasks(id) ON DELETE CASCADE
);

CREATE INDEX idx_looptag_events_task ON looptag_events (task_id, created_at);

-- Messages waiting for a card's main agent: sent by looptag agents with
-- `tell_agent`, or the text of a main-session hook. Delivered together, in
-- card order, as one follow-up when the main agent is next idle.
CREATE TABLE looptag_messages (
    id                BLOB PRIMARY KEY NOT NULL,
    workspace_id      BLOB NOT NULL,
    looptag_name      TEXT NOT NULL,
    from_session_id   BLOB,
    message           TEXT NOT NULL,
    delivered_at      TEXT,
    created_at        TEXT NOT NULL DEFAULT (datetime('now', 'subsec')),
    FOREIGN KEY (workspace_id) REFERENCES workspaces(id) ON DELETE CASCADE
);

CREATE INDEX idx_looptag_messages_pending ON looptag_messages (workspace_id, delivered_at);
