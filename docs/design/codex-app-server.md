# Codex: how LR drives the app-server

Status: current (December 2026, `@openai/codex@0.180.0`)
Scope: `crates/executors/src/executors/codex.rs` and `codex/`

LR runs Codex as `npx -y @openai/codex@<version> app-server` and talks to it
in JSON-RPC over stdio, one message per line. This note records how that works
since the move from Codex 0.86 to 0.180, what was measured against the real
CLI, and how to test against it again.

## No codex crates

Until December 2026 LR depended on OpenAI's `codex-core`, `codex-protocol`,
`codex-app-server-protocol` and `mcp-types` git crates, pinned at
`rust-v0.86.0`. They pulled a whole agent runtime into the build (262 crates,
including `starlark`, whose `allocative` dependency held the Rust toolchain
back), their own `rmcp`, `reqwest` and `lru`, and tied LR to one Codex
release.

`codex/protocol.rs` now defines only the messages LR sends and reads. It is
read leniently: unknown fields are ignored, unknown item and status values
become `Unknown`, so a newer CLI adding things does not break LR. To see the
whole protocol of the pinned CLI:

```bash
npx -y @openai/codex@0.180.0 app-server generate-ts --out /tmp/codex-ts
```

(`v2/ThreadItem.ts`, `v2/*Params.ts`, `v2/*Notification.ts`.)

Bumping the pinned version is a change to `Codex::base_command()` plus a check
against the real CLI (below), and re-capturing `fixtures/*.jsonl` from the new
version in the same change, with `fixtures/RECORDED_WITH` updated to match
(see "Fixtures must match the pin" in `testing.md`). There are no crates to
move in step.

## The session

| LR | Codex |
| --- | --- |
| initialize | `initialize`, then the `initialized` notification |
| login check | `getAuthStatus` (`requiresOpenaiAuth`, `authMethod`) |
| new run | `thread/start` with the settings, then `turn/start` with the prompt |
| follow-up | `thread/fork` of the previous run's thread, then `turn/start` |
| review | thread as above, then `review/start` with a custom target |
| `/compact` | `thread/fork`, then `thread/compact/start` |
| `/mcp` | `mcpServerStatus/list`, no thread |
| `/status`, `/init` when `AGENTS.md` exists | no Codex at all: LR writes a `StaticReply` line |
| run finished | `turn/completed`: `failed` → the LR run fails, otherwise it succeeds |

- **Session id = thread id.** The normalizer pushes the `thread.id` of every
  `thread/start` / `thread/fork` response. Follow-ups fork rather than resume,
  so the earlier thread stays as it was and a LR follow-up that goes back to
  an earlier run continues from that run (LR did the same before by copying
  rollout files). `thread/fork` is sent with `excludeTurns: true`; without it
  the response carries the whole history.
- **Settings.** `thread/start` takes model, provider, cwd, approval policy,
  sandbox, base and developer instructions. Everything else LR lets you set
  (reasoning effort and summary, `profile`, `include_apply_patch_tool`,
  `compact_prompt`) goes in `config`, as `config.toml` keys.
- **`on-failure` is gone.** Codex v2's approval policies are `untrusted`,
  `on-request` and `never`. LR's `OnFailure` setting now behaves as
  `on-request`.
- **Commit reminder and denial feedback** start another `turn/start` on the
  same thread when `turn/completed` arrives, instead of ending the run.

## Approvals and questions

Codex asks LR with server requests:

- `item/commandExecution/requestApproval` and `item/fileChange/requestApproval`
  → LR's approval service (`request_tool_approval`), under the item's id. The
  answer is `accept`, `acceptForSession` (auto-approve), `decline` (denied
  without a reason: the turn carries on) or `cancel` (denied with a reason:
  the turn stops and the reason goes back as a new turn, "User feedback: …").
  The feedback is queued before the answer is sent, because `cancel` produces
  the `turn/completed` that sends it.
- `item/tool/requestUserInput` → LR's question cards
  (`request_user_question`). Headers are made unique, since LR attributes
  answers by header; Codex gets answers back by question id.
- Anything else gets a JSON-RPC "method not found" error.

**Measured:** `item/started` for a command or file change arrives *before* its
approval request, with the same `itemId`. The approval service matches the
conversation entry by that id (`ToolCallMetadata`) at the moment the approval
is requested, so the entry is already there.

**Not reachable in practice:** Codex only uses `requestUserInput` in plan mode,
or in default mode with the `default_mode_request_user_input` feature, which
is "under development" in 0.180. With the feature on, `gpt-6-luna` still asked
in prose. The question path is covered by unit tests against the protocol's
types only.

## The conversation (`normalize_logs.rs`)

Entries are keyed by Codex's item id: created on `item/started`, grown by
deltas, settled on `item/completed`.

| Codex | LR entry |
| --- | --- |
| `agentMessage` (+ `item/agentMessage/delta`) | assistant message, streamed |
| `reasoning` (+ summary / text deltas) | thinking; the summary if there is one, else the raw text |
| `commandExecution` (+ output deltas) | `bash` command; shown unwrapped (`/bin/bash -lc "…"` → `…`) |
| `fileChange` | one `edit` entry per file: add → write, delete → delete, update → diff (+ rename) |
| `mcpToolCall` | `mcp:<server>:<tool>`; text results as Markdown, others as JSON |
| `webSearch`, `imageView`, `plan`, `contextCompaction` | web search, file read, plan, "Context compacted" |
| `exitedReviewMode` | the review, unless the same text just came as an agent message |
| `turn/plan/updated` | todo list |
| `thread/tokenUsage/updated` | token usage (last request vs. context window) |
| `error` / `warning` / failed `turn/completed` | error entries, without repeating the same error |
| user messages, sub-agents, hooks, … | nothing |

**Measured:** a review's result arrives twice, as an agent message and in
`exitedReviewMode`; agent messages are marked `commentary` or `final_answer`
(both are shown); `thread/started` carries the whole thread, so it is logged
without `turns`.

`fixtures/*.jsonl` are two real 0.180 sessions (a command with an approval, and
file changes), scrubbed of paths and account details; the normalizer tests
replay them.

## Models

`model/list` is unchanged (see `runtime-model-discovery.md`). With a ChatGPT
login, 0.180 offers only the `gpt-6*` / `gpt-5.6-luna` family:
`gpt-5.2-codex`, `gpt-5.2` and `gpt-5.1-codex-max` fail the turn with
`modelNotFound`. The behavioural variants in `default_profiles.json`
(`DEFAULT`, `HIGH`, `APPROVALS`, `MAX`) therefore name no model and use Codex's
default; specific models come from discovery. `MAX` now means
`model_reasoning_effort: max`. 0.180 adds the `max`, `ultra` and `persistent`
effort levels; LR accepts the first two.

## Testing against the real CLI

Unit tests (`cargo test -p executors codex`) cover the protocol, the
normalizer and the slash commands, including the real-session fixtures. A
real run needs Codex logged in (`npx -y @openai/codex@<version> login`).

**Talking to the CLI directly** is the quickest way to see what a version
sends. Spawn `app-server`, send `initialize`, `initialized`, `thread/start`
and `turn/start`, answer server requests, and log every line; the fixtures were
recorded that way. Use a cheap model (`gpt-6-luna`, effort `low`).

**Through LR**, start a normal (not `qa-mode`) server in a sandbox like the API
tests do (`LR_ASSET_DIR`, `LR_TEMP_DIR`, `LR_CACHE_DIR`, `HOME`,
`BACKEND_PORT=0`), with `CODEX_HOME` pointing at the real `~/.codex` for the
login, and a `profiles.json` in the sandbox assets with a cheap variant:

```json
{"executors":{"CODEX":{"LUNA":{"CODEX":{"model":"gpt-6-luna","model_reasoning_effort":"low","sandbox":"danger-full-access"}}}}}
```

Then drive it over the API (create a project with a throwaway git repo, a
task, `POST /api/task-attempts` with `{"executor":"CODEX","variant":"LUNA"}`,
follow-ups on `/api/sessions/<id>/follow-up`, reviews on
`/api/sessions/<id>/review`, approvals on `/api/approvals/<id>/respond`) and
read the conversation from `/api/execution-processes/<id>/normalized-logs/ws`.

**Clean up `~/.codex` afterwards.** A server that launches Codex rewrites the
`vibe_kanban` entry in `$CODEX_HOME/config.toml` to its own `mcp_task_server`
(see `mcp-registration.md`), so the sandbox points your Codex at the sandbox
build. Codex itself adds a `[projects."<path>"] trust_level` entry per
directory it runs in and a rollout file per thread under `sessions/`. Restore
the `vibe_kanban` entry to the live install's binary, and remove the trust
entries and rollouts for the sandbox paths. Don't run the sandbox on a copy of
`~/.codex` instead: Codex refreshes ChatGPT tokens, and a copy that rotates the
refresh token can log out the real one.

Checked this way for 0.180 (December 2026): a run with commands and a commit
reminder, a follow-up remembering the earlier run, an approved command, a
command denied with a reason, `/status`, `/mcp`, `/compact` and a follow-up
after it, a review, and the conversation rendered in the classic UI.
