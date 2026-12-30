-- User-chosen order of a project's repositories; lower positions come first.
-- Positions are only comparable between repos of the same project.
ALTER TABLE project_repos ADD COLUMN position INTEGER NOT NULL DEFAULT 0;

-- Backfill from the order repos were listed in before this column existed:
-- by display name (0 = first). rowid breaks ties between identical names.
UPDATE project_repos
SET position = (
    SELECT COUNT(*)
    FROM project_repos AS earlier
    JOIN repos AS earlier_repo ON earlier_repo.id = earlier.repo_id
    JOIN repos AS this_repo ON this_repo.id = project_repos.repo_id
    WHERE earlier.project_id = project_repos.project_id
      AND (
          earlier_repo.display_name < this_repo.display_name
          OR (earlier_repo.display_name = this_repo.display_name
              AND earlier.rowid < project_repos.rowid)
      )
);

CREATE INDEX idx_project_repos_project_position
ON project_repos (project_id, position);
