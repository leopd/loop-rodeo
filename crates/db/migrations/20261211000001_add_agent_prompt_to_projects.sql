-- Standing instructions for agents working on this project's tasks. Combined
-- with the global and per-agent prompts and given to the agent alongside the
-- task prompt. NULL when the project has none.
ALTER TABLE projects ADD COLUMN agent_prompt TEXT;
