-- User-chosen display order for projects; lower values sort first.
ALTER TABLE projects ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0;

-- Backfill from the order projects were shown in before this column existed:
-- newest first (0 = newest). rowid breaks ties between identical timestamps.
UPDATE projects
SET sort_order = (
    SELECT COUNT(*)
    FROM projects AS newer
    WHERE newer.created_at > projects.created_at
       OR (newer.created_at = projects.created_at AND newer.rowid > projects.rowid)
);
