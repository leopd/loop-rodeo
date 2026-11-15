-- Manual ordering of cards within a kanban column. Lower positions sit higher
-- in the column. Positions are only comparable between tasks in the same
-- project and status, and are fractional so a card can be dropped between two
-- others by writing a single row.
ALTER TABLE tasks ADD COLUMN position REAL NOT NULL DEFAULT 0;

-- Preserve the order boards showed before manual ordering existed: newest
-- first within each column. Each task's position is the number of tasks in
-- its column that are newer than it, so the newest gets 0. Ties on created_at
-- are broken by id so that no two tasks share a position.
UPDATE tasks
SET position = (
    SELECT COUNT(*)
    FROM tasks AS newer
    WHERE newer.project_id = tasks.project_id
      AND newer.status = tasks.status
      AND (
          newer.created_at > tasks.created_at
          OR (newer.created_at = tasks.created_at AND newer.id > tasks.id)
      )
);

CREATE INDEX idx_tasks_project_status_position
ON tasks (project_id, status, position);
