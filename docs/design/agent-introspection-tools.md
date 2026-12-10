# Design: Agent introspection tools

Status: **git tools implemented** (see "Phase 1"); everything under "Phase 2" is a
proposal that is not scheduled.
Scope: `crates/server/src/mcp/task_server.rs` (the `vibe_kanban` MCP server),
plus thin REST endpoints in `crates/server/src/routes` where one is missing.

## Problem

An agent running inside a VK workspace can see its own worktree, but not the
VK state around it: which branch VK compares it against, what the user sees in
the diff panel, whether VK thinks it has conflicts. When that state is wrong
(e.g. the card targets `main` but the work belongs on `release-2`), the agent
has to ask the user to fix it in the UI.

## Principles

- **Implicitly scoped to the current workspace.** The MCP server already
  resolves its workspace from the agent's working directory
  (`/api/containers/attempt-context`). Workspace tools take no workspace, task
  or project IDs; they are only registered when that lookup succeeds.
- **`repo` is optional.** It accepts a repo name or ID, and may be omitted when
  the workspace has a single repo.
- **Wrap the existing API**, don't reimplement it. The MCP server is an HTTP
  client of the VK backend, the same one the UI uses, so the UI picks up
  agent-made changes the same way it picks up its own.
- **Don't duplicate the CLI.** Agents already commit, push, rebase and open PRs
  with `git`/`gh`. Tools exist for state that only VK holds.
- Scoping is a guardrail, not a security boundary: the backend API is
  unauthenticated on localhost.

## Phase 1: git tools (implemented)

| Tool | Wraps | Notes |
|---|---|---|
| `get_context` | `GET /api/containers/attempt-context` | Now re-fetched on every call; previously cached at MCP startup, so it went stale after a target-branch change or branch rename. |
| `get_branch_status` | `GET /api/task-attempts/{id}/branch-status` | Ahead/behind target, uncommitted/untracked counts, rebase/conflict state, merges and PRs. |
| `list_branches` | `GET /api/repos/{id}/branches` | Newest first; optional substring `query` and `limit`. Marks the current target. |
| `set_target_branch` | `POST /api/task-attempts/{id}/change-target-branch` | Validates the branch exists. Classic UI follows within ~5s (branch status polls; the diff stream rechecks the target every second). |
| `rename_branch` | `POST /api/task-attempts/{id}/rename-branch` | Renames the workspace branch in every repo. Refused while a PR is open. |
| `get_diff` | `POST /api/task-attempts/{id}/diff` (new) | See below. |

### `get_diff`

The diff panel shows, per repo, the **worktree** (including uncommitted and
untracked changes) against the **merge-base** of the workspace branch and the
target branch. `get_diff` returns the same thing, computed by the same code
(`diff_stream::compute_repo_diff`), so the file list matches the panel exactly.

Per repo it returns `target_branch`, `base_commit`, and per file: change kind,
old/new path, line counts and a unified patch. Patches are rendered in the MCP
server from the old/new contents and are capped by a byte budget (`max_bytes`,
default 100 KB); files past the budget come back with `patch_omitted: true` and
can be fetched with `paths`. `stats_only: true` skips patches entirely.

`base_commit` is also useful on its own: `git diff <base_commit>` in the repo
reproduces the panel with the agent's own tooling.

## Phase 2: proposed, not scheduled

### Dev server and previews
- `start_dev_server` — wraps `POST /task-attempts/{id}/start-dev-server`.
- `get_dev_server` — running state, detected URL, recent log lines.
  Lets the agent check the same preview the user sees.

### Script output
- `get_script_output(kind: setup | cleanup | dev_server, tail?)` — the last
  run's exit code and log tail from the execution process. Today an agent whose
  setup script failed has no way to see why.

### Sibling attempts and history
- `list_attempts` — other attempts (workspaces) on the same task, with
  executor, branch, status and diff stats.
- `get_attempt_summary(attempt)` — first user message, final agent message and
  diff stats of another attempt, so a retry can learn from a previous one.

### Subtasks
- `create_subtask(title, description?, start?: bool)` — `create_task` with
  `parent_workspace_id` set to the current workspace, optionally started with
  the same executor. Pairs with a `list_subtasks` over `/children`.

### Notifying the user
- `notify_user(message)` — non-blocking counterpart to `ask_user_question`
  ("PR is up", "blocked on X"), surfaced as a notification / conversation entry.

### Own card
- Make `task_id` optional on `get_task`/`update_task`, defaulting to the
  current card, so the agent can refine its own title and description.

### Deliberately excluded
- Push, PR creation, force-push, rebase: the agent does these with `git`/`gh`.
- Merge: writes to the target branch; stays a user action.
- Delete task/attempt.
