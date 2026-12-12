-- A short markdown note the coding agent keeps up to date with where the task
-- stands ("PR open: <link>, waiting on CI"). Shown on the kanban card in place
-- of the description, which is the prompt and says nothing about progress.
-- NULL until an agent sets one.
ALTER TABLE tasks ADD COLUMN status_summary TEXT;
