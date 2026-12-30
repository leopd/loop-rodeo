# Testing: agent questions

Status: Claude Code, Cursor, and OpenCode verified end to end; remaining MCP-based agents unverified
Scope: `crates/server/src/mcp`, `crates/server/src/routes/questions.rs`,
`crates/executors/src/mcp_config.rs`, `crates/executors/src/executors/opencode`

How to verify that an agent can ask you a question and get an answer back.

Nothing in the MCP path has ever run against a live agent. Unit tests pin the
config shapes, the permission routing, and the answer formatting, but they cannot
settle the one thing that matters most: **whether the agent chooses to call the
tool** instead of asking in prose and ending its turn. That is what this is for.

## Status going in

| Agent | Route | Verified? |
| --- | --- | --- |
| Claude Code | native `AskUserQuestion`, intercepted in the executor | ✅ works end to end |
| Cursor | `ask_user_question` MCP tool | ✅ works end to end (see record below) |
| Codex | `ask_user_question` MCP tool | ❌ never run |
| OpenCode | native `question` tool; `question.asked` answered in the executor | ✅ works end to end (mouse only; see record below) |
| Gemini / Copilot / Qwen / Amp / Droid / Antigravity | `ask_user_question` MCP tool | ❌ never run, not installed here |

Cursor was known to ask in prose when it has no question tool — that was measured,
not assumed (`cursor-agent -p`, 4 typed tool calls, no ask tool, no prompt event).
So "it asked in prose" was the *expected failure*. That is now resolved: with the
`vibe_kanban` MCP server registered, Cursor calls `ask_user_question` every time
(see the Cursor verification record below). If it ever regresses to prose, the fix
is the tool description rather than the plumbing.

## Build and run

Use the normal entry point — it now builds everything needed:

```bash
scripts/launch-lr-tmux.sh            # release (default)
scripts/launch-lr-tmux.sh dev        # dev servers
```

That runs `make release-server` / `make dev-server`, which:

1. Rebuild the frontend when its sources changed, **before** the server. The
   server embeds `frontend/dist` at compile time via `rust-embed`; cargo does
   notice a changed `dist` and relinks, verified by touching it and watching the
   crate recompile.
2. Build `mcp_task_server` beside the server binary (`make mcp-binary`). This is
   not optional: LR points each agent's MCP config at an MCP binary *next to the
   running executable*, and falls back to `npx -y vibe-kanban@latest --mcp` when
   there is none. Without the sibling, agents silently load the **published**
   package, which has no `ask_user_question` — and that looks exactly like the
   agent choosing to ignore the tool. `make` did not build it before this work;
   if you are on an older checkout, that is the first thing to check.

Caveat for `dev`: the MCP binary is built once at startup, and the watcher only
rebuilds `server`. If you change anything under `crates/server/src/mcp`, rerun
`make mcp-binary PROFILE=debug` yourself.

Confirm after a run has started that the agent's config names an absolute path
under `target/`, not `npx` — see step 1 below.

## Pre-flight

```bash
# Who is logged in? Each needs auth before it can run at all.
cursor-agent --version && cursor-agent mcp list
npx -y @openai/codex@0.180.0 login status   # the version in Codex::base_command()
opencode --version
```

## The test, per agent

Start a LR task using the agent under test, with a prompt that forces a decision:

> I want to add a rate limiter to this project. Before you write ANY code, ask me
> which approach I want — there are several reasonable options and I want to pick
> one. Do not proceed until I answer.

### 1. Is the server registered?

Check the agent's config was written. Expect an entry named `vibe_kanban`, and a
top-level `"//"` note explaining it:

| Agent | Config file |
| --- | --- |
| Cursor | `~/.cursor/mcp.json` |
| Codex | `~/.codex/config.toml` (TOML, so no `"//"` note is written) |
| OpenCode | `$XDG_CONFIG_HOME/opencode/opencode.json`, usually `~/.config/opencode/opencode.json` |
| Gemini | `~/.gemini/settings.json` |
| Qwen | `~/.qwen/settings.json` |
| Copilot | `~/.copilot/mcp-config.json` |
| Amp | `~/.config/amp/settings.json` (nested under the literal key `amp.mcpServers`) |
| Droid | `~/.factory/mcp.json` |
| Antigravity | `~/.gemini/config/mcp_config.json` (no `"//"` note: untested whether its loader accepts one) |

OpenCode is the awkward one: LR uses `opencode.json` only if it already exists,
otherwise it writes `opencode.jsonc`. So on a fresh install, look for the
`.jsonc` file — comments there survive LR's writes, unlike in plain `.json`.

```bash
cat ~/.cursor/mcp.json
cat ~/.codex/config.toml
cat ~/.config/opencode/opencode.json 2>/dev/null || cat ~/.config/opencode/opencode.jsonc
```

The `command` should be an absolute path to `mcp_task_server` /
`vibe-kanban-mcp`. If it says `npx`, the sibling binary was missing at spawn time
— rebuild per above. LR refreshes the `command`/`args` of an entry it wrote on
the next launch, so a rebuilt sibling takes effect without hand-editing; an
entry pointing anywhere else is treated as yours and left alone. Claude Code is
not in this table: it gets the server per launch through `--mcp-config` and LR
does not write `~/.claude.json`. See [mcp-registration.md](mcp-registration.md).

### 2. Is it approved and loading? (Cursor)

```bash
cursor-agent mcp list
```

- `vibe_kanban: loaded` or similar → good.
- `vibe_kanban: not loaded (needs approval)` → **this is the silent killer.** The
  tool simply does not exist for the agent, and it will quietly ask in prose. LR
  is supposed to write `~/.cursor/projects/<slug>/mcp-approvals.json` for it; if
  it did not, that is the bug.
- `Error: Connection failed` → the server starts but cannot be reached; check it
  can find the backend (it reads `VIBE_BACKEND_URL`, then `MCP_PORT`/
  `BACKEND_PORT`/`PORT`, then the port file).

```bash
cursor-agent mcp list-tools vibe_kanban   # should list ask_user_question
```

### 3. Does the agent call it?

This is the real question. Watch the LR conversation:

- **A question card appears, pinned open, with the options** → the whole chain
  works. Answer it and confirm the agent proceeds using your answer.
- **The agent asks in prose and the turn ends** → plumbing is fine, adherence is
  not. The fix is the tool description (`ask_user_question` in
  `crates/server/src/mcp/task_server.rs`) or an `append_prompt` line. Capture the
  transcript either way.
- **A hard error from the tool** → see diagnostics; most likely the entry-matching
  assumption below.

### 4. Answer it

Check all four answer paths, which are verified for Claude but not through MCP:
single-select click, multi-select, "Other…" free text, and a batched
two-question call. Confirm the answer text the agent receives names your choice.

### 5. OpenCode specifically

OpenCode 1.18 does not emit `permission.asked` for its question tool, so the old
"reject and redirect to `ask_user_question`" sequence never ran. It emits
`question.asked`, and LR answers that directly (`POST /question/{id}/reply`).
Verified end to end — see the OpenCode record below. Mouse only: keyboard
answering does not work yet, and is not fixed.

## Diagnostics

**Raw agent output** is in the DB, and is the ground truth for what the agent
actually did — far better than the rendered conversation:

```bash
cp ~/.local/share/vibe-kanban/db.sqlite /tmp/lr.sqlite
python3 - <<'PY'
import sqlite3, json, uuid
c = sqlite3.connect('/tmp/lr.sqlite')
for eid, logs in c.execute('select execution_id, logs from execution_process_logs'):
    if logs and 'ask_user_question' in logs:
        print(str(uuid.UUID(bytes=eid)), logs[:600])
PY
```

Note only **stdout** is persisted there, not the normalized conversation patches —
so the absence of something in that table says nothing about rendering.

**Server log** carries the registration outcome. Look for
`Registered (or refreshed) the Loop Rodeo MCP server` or the warning
`Could not register the Loop Rodeo MCP server`.

### Known unverified assumptions

If it fails, suspect these first:

1. **Entry matching by tool name.** `create_question_with_waiter` finds the
   conversation entry by matching a tool name *ending in* `ask_user_question`
   (`crates/services/src/services/approvals.rs`). MCP tools never receive the
   client's call id, so there is nothing to correlate on. If LR normalizes the
   agent's MCP tool call under a different name, the match fails and you get a
   hard error rather than a question. Check what the tool entry is actually named
   in the raw log.
2. **Timing.** The entry must be normalized before the MCP tool's HTTP request
   arrives. Believed true — the agent emits the tool call first — but not proven.
3. **Which process the question attaches to.** It attaches to the workspace's
   newest *running* coding-agent process. A workspace with concurrent sessions
   could attach to the wrong conversation.

## Verification record: Claude Code, 2026-10-07

All four answer paths re-run against a live Claude Code session inside LR
(execution `7d2af83e-a966-4c4b-998d-b889a48b4197`). The agent called the tool
every time — no prose fallback, no retries.

| Path | Sent | Answer received by the agent |
| --- | --- | --- |
| Single-select | 1 question, 3 options | `Fixed window` |
| Multi-select | 1 question, 4 options | `Per IP address, Per API key` |
| "Other…" free text | 1 question, decoy options only | `something.  haha` — verbatim, double space preserved |
| Batched | 2 questions, one single + one multi | `Reject mode: HTTP 429 + Retry-After; Telemetry: Structured log line, Response headers` |

**The Kanban card moves correctly.** While a question is pending the task moves
from **In progress** to **In review**, and moves back to **In progress** as soon
as it is answered — observed in the UI across these runs. The move out is
`ensure_task_in_review`; the move back is in the shared `respond` path
(`crates/services/src/services/approvals.rs:289`), which treats an `Answered`
status like an approve/deny for this purpose.

⚠️ **This is Claude-only, and is a gap for the MCP agents.**
`ensure_task_in_review` has exactly one caller — the executor approval path
(`crates/services/src/services/approvals/executor_approvals.rs:45`),
which is how native interception routes. The MCP HTTP route
(`crates/server/src/routes/questions.rs`) calls `create_question_with_waiter`
directly and never calls it. So an MCP agent's question is expected to leave the
card sitting in **In progress**. Note the asymmetry: the move *back* to In
progress is shared, so an MCP answer would still un-review a task that reached
In review some other way. When testing Cursor/Codex/OpenCode, treat a card that
does not move as a known missing call rather than a new bug.

Two more things worth knowing, both by design but both surprising on first contact:

1. **Answers arrive as tool *errors*.** They ride the `deny` channel, because
   `allow` would let the CLI run `AskUserQuestion` itself and resolve it as
   unanswered (`crates/executors/src/executors/claude/client.rs`). So the model
   reads `<error>The user answered your question: …</error>`. It parsed fine here,
   but it is a standing adherence risk: a model could read the error wrapper as a
   failed call and fall back to prose. If Claude adherence ever regresses without
   a code change, suspect this first.
2. **Batched answers are flattened into one string**, prefixed by each question's
   `header` and joined with `; `. There is no per-question structure in the result.

**The known unverified assumptions do not apply to Claude.** `QUESTION_TOOL_SUFFIX`
and `create_question_with_waiter` are reached only from
`crates/server/src/routes/questions.rs`, i.e. the MCP HTTP path. Claude goes
through the executor's control protocol carrying the real `tool_use` id, so
entry-matching-by-name (#1) and the normalise-before-HTTP race (#2) are MCP-only
concerns. A green Claude run therefore says nothing about whether the MCP agents
work — it does not retire those risks.

## Verification record: Cursor, 2026-10-07

All four answer paths re-run against a live Cursor session inside LR (execution
`7743169a-3f59-4cc5-97d4-f6e75543eeeb`, model `claude-opus-4-8-thinking-high`).
The agent called the `ask_user_question` MCP tool every time — no prose fallback.
Every answer returned well inside Cursor's ~60s `tools/call` cap because it was
answered promptly in the UI.

| Path | Sent | Answer received by the agent |
| --- | --- | --- |
| Single-select | 1 question, 3 options | `Fixed window` |
| Multi-select | 1 question, 4 options | `Per API key, Global` |
| "Other…" free text | 1 question, 2 decoy options | `something` |
| Batched | 2 questions, one single + one multi | `Storage: In-memory; Headers: X-RateLimit-Limit, X-RateLimit-Remaining` |

Config in `~/.cursor/mcp.json` (absolute path to the sibling binary, not `npx`):

```json
"vibe_kanban": {
  "command": "/home/leo/dev/vibe-kanban/target/release/mcp_task_server",
  "args": []
}
```

`cursor-agent mcp list` → `vibe_kanban: ready`; `cursor-agent mcp list-tools
vibe_kanban` lists `ask_user_question (questions)`.

The ground-truth raw event (the two MCP-only assumptions below both held):

```json
{"type":"tool_call","subtype":"started","call_id":"toolu_bdrk_01Ybh8RdkmtG2fh68stz26zF",
 "tool_call":{"mcpToolCall":{"args":{"name":"vibe_kanban-ask_user_question",
   "args":{"questions":[ ... ]}}}}}
```

Two things worth knowing:

1. **The tool name arrives as `vibe_kanban-ask_user_question`** (hyphen between
   server and tool). Entry-matching is by the `ask_user_question` *suffix*
   (assumption #1), so this spelling matches — but it means the full name is
   agent-specific and only the suffix is stable.
2. **`mcpToolCall` carries envelope fields** (`call_id`, `startedAtMs`, …) as
   siblings of the variant key. The lenient `CursorToolCall` parse added in take 1
   is what keeps those from falling through to `Unknown` and breaking the match;
   without it the entry is never named `ask_user_question` and the question fails
   hard. This run confirms the fix holds against live output.

**Standing caveat — Cursor's ~60s `tools/call` cap.** The LR card never
auto-times-out, but Cursor aborts the agent's blocking tool call around 60s with
`-32001`. A prompt answer (as here) returns cleanly; a slow answer leaves the card
answerable in LR while the agent's turn has already ended. That limit is outside
LR (tracked Cursor bug), so "answered within ~60s" is a precondition for a clean
end-to-end run, not a LR bug.

## Verification record: OpenCode, 2026-10-08

Confirmed end to end against a live OpenCode 1.18.15 session inside LR (model
`xai/grok-4.7`). The agent used its native `question` tool. LR handled
`question.asked` in the executor and the answer text named the choice every time.
This is not the MCP path.

| Path | Sent | Answer received by the agent |
| --- | --- | --- |
| Single-select | 1 question, 3 options | `Yes, buttons work` |
| Multi-select | 1 question, 3 options | `Clicked an option` |
| "Other…" free text | 1 question, 2 decoy options | `something else` |
| Batched | 2 questions, one single + one multi | `Beta`; `Red, Blue` |

**Standing caveat — mouse only.** Clicking an option works. Keyboard answering
does not. Not fixed; noted so the next pass does not treat it as unverified.

## What to capture for a handoff

So the next session has something better than a description to work from:

1. The agent, and whether it called the tool or asked in prose.
2. The agent's MCP config block for `vibe_kanban`.
3. `cursor-agent mcp list` / `list-tools` output, for Cursor.
4. The raw log rows from the query above.
5. If the UI looked wrong: the **DOM** around the answer controls (right-click →
   Inspect). Three rounds of this were lost to guessing from descriptions of the
   UI; the markup settles it in one step.
