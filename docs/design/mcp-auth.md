# Design: Who is calling the `vibe_kanban` MCP server?

Status: findings, plus the DNS-rebinding `Host` check (implemented 2026-12-24). Everything else here is unimplemented. Written 2026-12-15.
Scope: `crates/server/src/mcp/task_server.rs`, `crates/server/src/bin/mcp_task_server.rs`,
`crates/server/src/middleware/origin.rs`, `crates/executors/src/mcp_config.rs`.

## How it works today

There is **no authentication and no authorization** anywhere on this path.

1. `ensure_vk_server_registered` writes a `vibe_kanban` stdio entry into each
   agent CLI's *global* config (`~/.cursor/mcp.json`, `~/.claude.json`, ...). The
   same entry is therefore loaded by every session of that CLI, inside VK or not.
2. The agent CLI spawns `mcp_task_server` as a child. It finds the backend from
   `VIBE_BACKEND_URL`, `MCP_PORT`/`BACKEND_PORT`/`PORT`, or the port file, and
   talks to it over plain HTTP. No token, no header, nothing to present.
3. The backend's `/api` has one guard, `middleware::validate_origin`. It rejects
   cross-origin *browser* requests, and lets through any request without an
   `Origin` header — i.e. every non-browser local process. The MCP server, the
   agent's own `curl`, and any other program running as any local user get the
   same full API, including `/api/terminal/ws` (a shell), `/api/config`,
   `/api/profiles` and `/api/mcp-config`.

## How the caller is identified

There are two hops, and identity only exists on the second:

```
agent CLI  --MCP over stdio-->  mcp_task_server  --HTTP-->  VK backend
(MCP client)                    (MCP server; HTTP client)
```

The MCP messages from the agent carry no identity. Instead `mcp_task_server`,
acting as an HTTP client, reads **its own** working directory
(`std::env::current_dir()`) and sends it to the backend as `container_ref`
(`fetch_context`, `ask_user_question`). That directory identifies the agent
only because a child process inherits its parent's cwd, and the agent CLI is
started in the workspace. It is fixed at spawn: the agent `cd`-ing in its shell
changes nothing. The backend maps the path to a workspace with
`Workspace::resolve_container_ref_by_prefix` (exact match, or the parent
directory to cover `agent_working_dir`).

Consequences:

- It identifies a **workspace**, not an agent or an execution process. The
  question route then picks "the running coding agent for this workspace"
  (`ExecutionProcess::find_running_coding_agent_for_workspace`), so two
  concurrent processes in one workspace cannot be told apart.
- It is a claim, not a credential. Any process can send any `container_ref`.
- Outside VK the path matches nothing, so `init` drops the workspace tools
  (`WORKSPACE_TOOLS`). The global tools stay: `list_projects`, `create_task`,
  `update_task`/`delete_task` on **any** task id, `start_workspace_session`, and
  `update_setup_script`/`update_cleanup_script`/`update_dev_server_script`.
- The only per-caller rule is `is_own_task`: an agent may not rewrite the
  description of its own task.

VK already puts better identifiers in the agent's environment
(`crates/local-deployment/src/container.rs`, `start_execution`): `VK_WORKSPACE_ID`,
`VK_TASK_ID`, `VK_SESSION_ID`, `VK_EXECUTION_ID`. The MCP server ignores them.
Whether each agent CLI passes its environment through to stdio MCP servers has
**not been measured**; some CLIs (Codex, at least historically) start MCP
servers with a filtered environment, which is a plausible reason cwd was used.

## Should we authenticate agents?

**Not against the agent itself.** Agents run as the same OS user with an
unrestricted shell. They can read any token file VK writes, call the REST API
directly, or edit the workspace DB. Per-agent authorization enforced in the MCP
server would be bypassed with `curl`; enforced in the backend it would be
bypassed by reading the token. Under the current execution model there is no
privilege boundary between an agent and the user to defend.

What is worth doing, roughly in priority order:

1. **Attribution, not authentication.** Have the MCP server send
   `VK_EXECUTION_ID` (falling back to cwd when absent) so calls are tied to the
   exact execution process. That fixes the "which process asked?" ambiguity,
   lets the UI/log say *which* task's agent created, edited or deleted a task,
   and costs nothing. Needs a per-CLI check that the env var survives.
2. **Narrow the blast radius of prompt injection.** The tools with lasting
   effects beyond the caller's own task are `update_*_script` (a setup script
   runs in every future workspace of the project), `delete_task`, and
   `update_task` on other tasks. Options: drop the script tools from the MCP
   surface, or route them through the existing approval/question flow. This
   doesn't stop a determined agent (it has a shell), but it stops the MCP
   server from being the easy, advertised path.
3. **Protect the backend from things that are not our agents.** This is where
   real authentication pays off:
   - With `HOST=0.0.0.0` the whole unauthenticated API, terminal included, is
     open to the network. The server's own default was always `127.0.0.1`, but
     `make release-server` and the frontend dev server (`vite --host`) listened
     on all interfaces. Since 2026-12-25 both default to loopback, and
     `run-docker` publishes the port on `127.0.0.1` only.
   - DNS rebinding: a page on `http://evil.example:<port>` rebound to
     `127.0.0.1` sends `Origin` and `Host` that are both `evil.example:<port>`,
     which passes `validate_origin`'s same-origin check. Server side checked
     2026-12-24 against the live build: `POST /api/health` with that header
     pair gets 405 (passed the guard), with `Host: 127.0.0.1:3333` gets 403. The
     browser side (that a rebound page sends those headers) is standard
     behaviour and was not re-tested.
     **Fixed 2026-12-24:** `validate_origin` now checks `Host` on every `/api`
     request, with or without `Origin` (`host_allowed`). Allowed: IP literals,
     `localhost`/`*.localhost`, the machine's hostname and `<hostname>.local`,
     `*.ts.net`/`*.trycloudflare.com` (their DNS is the tunnel provider's, so
     cannot be rebound), and the hosts in `VK_ALLOWED_ORIGINS`. The static
     frontend is still served for any Host; it holds nothing secret.
   - A per-launch bearer token (written `0600` beside the port file, required
     on `/api`, injected into the frontend) would stop other local users and
     anything browser-borne. It would not stop our own agents, by the argument
     above.
