# How agents get LR's MCP server

Status: implemented
Scope: `crates/executors/src/mcp_config.rs`, `crates/executors/src/executors/claude.rs`

Every agent LR launches needs the `vibe_kanban` MCP server for
`set_status_summary`, `ask_user_question` and the task tools. This note covers
how the server definition reaches each agent, and why it is not simply written
once into the agent's config file.

## The incident (2026-12-15)

A Claude Code agent reported its `vibe_kanban` server as
`ENOENT: posix_spawn '/home/leo/dev/vibe-kanban/target/release/mcp_task_server'`.
The task kept running without the tools, so its card summary never updated.

- The running LR had been started from `~/dev/vibe-kanban`. That directory was
  later renamed to `~/dev/old-wrong-lr`, and a fresh, unbuilt checkout was made
  at the old path. The server kept running from the renamed directory, and its
  `mcp_task_server` sibling was still there.
- `~/.claude.json` had a user-scope `vibe_kanban` entry with the **old**
  absolute path. LR wrote it once, at first registration.
- `register_lr_server` refused to touch an existing entry, so nothing ever
  corrected it. `ensure_lr_server_registered` ran before every launch and never
  checked whether the registered command existed.
- Claude Code treats a failed MCP server as non-fatal. LR's prompt says to use
  the tools "*if* you have" them. Every layer tolerated the failure, so the run
  looked normal.

## Root cause

LR wrote a snapshot (an absolute path to one particular build on disk) into
machine-wide, shared state (an agent's user-level config), and treated
"first writer wins" as a rule. Anything that moves, renames, cleans or rebuilds
that checkout, and any second LR instance on the machine, leaves the entry
wrong. Nothing in the launch path checks the entry or reports a failed server.

## Design

### Claude Code: per launch, never in `~/.claude.json`

`ClaudeCode::spawn_internal` passes
`--mcp-config={"mcpServers":{"vibe_kanban":{...}}}` on every launch, including
follow-ups. The definition is resolved at spawn time from the running
executable (`vibe_kanban_mcp_config_arg`). `ensure_lr_server_registered` skips
Claude Code (`registered_per_launch`).

Measured with Claude Code 2.1.311, using an isolated `CLAUDE_CONFIG_DIR` whose
`.claude.json` had a broken user-scope `vibe_kanban` entry:

| Launch | init `mcp_servers` |
| --- | --- |
| no `--mcp-config` | `{"name":"vibe_kanban","status":"failed","source":"user"}` |
| with `--mcp-config` | `{"name":"vibe_kanban","status":"connected","source":"dynamic"}` |

So the per-launch definition wins a name clash with a stale user entry. No cleanup
of `~/.claude.json` is needed, and LR does not write to that file. Claude Code
rewrites the file itself constantly, so a read-modify-write from LR would risk
losing its changes.

`--mcp-config` is variadic (`<configs...>`). It is passed in `--mcp-config=<json>`
form so that it cannot consume the argument after it. A test with
`--append-system-prompt` immediately after it confirmed this.

A stale `vibe_kanban` entry that an older LR left in `~/.claude.json` stays
there. LR-launched agents ignore it, but a `claude` session you start by hand
still tries to load it. Delete it if it bothers you.

### Other agents: refresh LR's own entry

Cursor, Codex, OpenCode, Gemini, Qwen, Copilot, Amp, Droid and Antigravity still read the
server from their config file. `register_lr_server` now keeps LR's entry
current:

- **Who owns the entry.** An entry is treated as LR's (`is_lr_written`) when it
  runs `mcp_task_server`, `vibe-kanban-mcp` or `npx … vibe-kanban[@…]`. LR
  leaves anything else alone, because it belongs to the user.
- **What gets refreshed.** Only `command` and `args` are refreshed. Other keys
  (`env`, `enabled`, …) are left untouched. Once the entry is current, nothing
  is written.
- **Cursor.** Cursor's approval hash covers the definition, so a refresh
  un-approves the server. This is safe because Cursor's approval pass
  (`cursor/mcp.rs`) runs after registration and approves whatever is in the
  config.

Known limitation: two LR instances on different builds that launch the same
file-configured agent will rewrite the entry back and forth. Each launch still
gets its own LR's binary at the moment it starts. If that becomes a problem,
the fix is a per-launch override for that agent. For example, Codex accepts
`-c mcp_servers.vibe_kanban.command=…`.

### Report a failed server

Claude's init message lists every MCP server's status. If `vibe_kanban` is
`failed`, the log processor adds an error entry to the conversation
(`ClaudeLogProcessor::lr_mcp_server_failure`), and the server log gets a
warning. Only `failed` counts, because `pending` may still connect. Other
servers failing is not LR's concern.

The no-sibling fallback to `npx vibe-kanban@latest` now logs a warning. The
published package's tools do not match a development build, for example it
has no `set_status_summary`.

## Not covered

- Other agents have no failed-server detection. Each would need its own probe:
  Cursor has `cursor-agent mcp list`, and other agents may have nothing
  comparable.
- No test spawns a real Claude process with the flag. The argument form and the
  precedence were checked manually with the commands above.
