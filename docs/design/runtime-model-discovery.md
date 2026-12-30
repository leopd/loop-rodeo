# Design: Runtime model discovery

Status: implemented. Discovery is a **manual** action — see "Revision 2" for how and
why that replaced the automatic startup pass, "As built" for earlier deviations, and
"Observability" for how to debug a probe
Scope: `crates/executors`, `crates/server/src/routes/config.rs`, frontend selectors

## Problem

The set of coding agents (`BaseCodingAgent`) is necessarily hard-coded — each has a
different CLI surface, log format, and MCP config shape. The set of **models** per
agent is also hard-coded today, in `crates/executors/default_profiles.json`, as one
profile variant per (model × effort) pair:

```json
"OPUS_5_HIGH": {
  "CLAUDE_CODE": {
    "model": "claude-opus-5",
    "dangerously_skip_permissions": true,
    "env": { "CLAUDE_CODE_EFFORT_LEVEL": "high" }
  }
}
```

That list goes stale every few weeks and was maintained by running agent skills
(`.cursor/skills/update-{claude-code,cursor-agent,opencode}-models`, since removed; see
"What this replaces") against the repo and shipping a new LR release. Users on an older LR cannot select a model that their
locally-installed agent already supports.

Goal: **discover the model list from the installed agents at runtime**, once per LR
launch, and fall back to the bundled static list when discovery isn't possible.

## Key constraint discovered while surveying

Model discovery is *not* uniform across agents. Verified on this machine:

| Agent | Discovery mechanism | Verified |
|---|---|---|
| `CODEX` | `codex app-server` JSON-RPC method **`model/list`** (v2 API). Returns `{id, model, displayName, description, supportedReasoningEfforts[], defaultReasoningEffort, isDefault}` per model | ✅ ran it live against pinned `@openai/codex@0.86.0`, and again against `0.180.0` (December 2026; see `codex-app-server.md`) |
| `OPENCODE` | `opencode models` → `provider/model` lines. Richer: the local server LR already spawns (`opencode serve`) exposes `GET /provider`, which returns display names **and** context windows — LR already parses this in `executors/opencode/models.rs` | ✅ `opencode models` works |
| `CLAUDE_CODE` | **No** `--list-models` / `models` subcommand exists. `--model` accepts an alias (`fable`, `opus`, `sonnet`) or a full ID, passed straight through to the API with no client-side allow-list | ✅ confirmed via `claude --help` |
| `CURSOR_AGENT` | `cursor-agent --list-models` — **requires authentication**. Format is `id - Human Label` under an `Available models` header | ✅ verified both ways: logged out it replies `Error: Authentication required. Run 'agent login'...` and **still exits zero**, so the exit status can't be used to detect it; logged in it returns 256 models |
| `ANTIGRAVITY` | `agy models` — non-TTY stdout is `<slug>\t<display name>` (stderr prints `Fetching available models...`). Effort is baked into each slug | ✅ verified live against `agy@1.6.5` (23 models); `additional_params` are skipped because `agy models` rejects session flags |
| `DROID`, `GEMINI`, `QWEN_CODE`, `AMP`, `COPILOT` | none investigated — **explicitly out of scope**, these stay frozen on their static lists | — |

So the design must treat discovery as an **optional, per-agent capability with a
static fallback**, not as a uniform replacement for `default_profiles.json`.

### Codex is the best case, and it reuses plumbing LR already has

`codex app-server` is already how LR drives Codex (`executors/codex.rs:287` spawns it;
`executors/codex/jsonrpc.rs` holds the `JsonRpcPeer`). Adding discovery means one extra
request on a short-lived connection — no new transport, no output parsing.

Verified live, unauthenticated (no `~/.codex/auth.json` on this machine):

```
→ {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"lr","version":"0.0.1"}}}
→ {"jsonrpc":"2.0","id":2,"method":"model/list","params":{}}
← {"id":2,"result":{"data":[{"id":"gpt-5.2-codex","displayName":"gpt-5.2-codex",
     "description":"Latest frontier agentic coding model.",
     "supportedReasoningEfforts":[{"reasoningEffort":"low",...},{"medium"},{"high"},{"xhigh"}],
     "defaultReasoningEffort":"medium","isDefault":true}, ...]}}
```

Two things worth noting:

- It **works unauthenticated**, returning the CLI's baked-in list. Codex logs
  `failed to refresh available models: unexpected status 401` to stderr and serves the
  fallback anyway. So discovery degrades gracefully rather than erroring — but it also
  means an unauthenticated probe returns a *stale-ish* list, and the result should be
  re-probed after login rather than cached as authoritative.
- When authenticated it refreshes from `chatgpt.com/backend-api/codex/models`, i.e. the
  list is genuinely live and will pick up new models without a LR release. This is
  exactly the property we're after.
- The response is paginated (`limit` / `cursor` / `nextCursor`) — follow the cursor.

### Claude Code specifically

Claude Code has no `--list-models` subcommand, but it does answer a `list_models`
control request on the stream-json channel LR already uses to drive a session. Its
options are, in preference order:

1. A `list_models` control request against the pinned CLI. Returns the *selectable*
   catalogue — ids, display names, descriptions, and per-model
   `supportedEffortLevels` — filtered by the session's provider, settings cascade,
   and enforcement policy. Works with whatever credentials the CLI already has, so
   OAuth subscribers are covered, and it honours managed-settings allowlists that an
   API query cannot see.
2. `GET https://api.anthropic.com/v1/models` when `ANTHROPIC_API_KEY` is present in
   the agent's resolved env. Exact ids + display names, but no effort dimension, and
   unavailable to subscription users.
3. Static bundled list (pre-discovery behaviour).

The catalogue returns aliases (`opus`, `sonnet`) alongside full ids and bracketed
context-window variants (`opus[1m]`). Aliases are what `--model` accepts and what
the CLI itself resolves, so (1) uses `value` verbatim rather than `resolvedModel` —
`claude-opus-5[1m]` is a resolution target, not a valid argument. This removes the
old concern about aliases silently resolving to an old model on an old pinned CLI:
the catalogue is produced *by* that pinned CLI, so it describes what the CLI will
actually do.

The resolution itself is firmly CLI-side, though, which is what makes the pin a
model gate in practice. Same account, same day: `opus` resolves to `claude-opus-5`
on 2.1.219 and `claude-opus-5-5` on 2.1.311; `haiku` goes from
`claude-haiku-4-5-20251001` to `claude-haiku-5-5`. Nothing server-side rescues a
stale pin from serving a stale model behind a current-looking alias.

Entries the pinned CLI cannot select are marked `disabled` and carry a
`cc-update-required-*` id. They are dropped from discovery, but logged.

That log line reads like "our pin is too old to reach this model", and it was
originally written that way. It is weaker than that. Measured 2026-11-14: the
`Fable 5.1 (disabled)` entry asking to "Update to 2.1.255+" is returned *unchanged*
by 2.1.219, 2.1.311, and 2.1.325 on the same account — three CLIs, two of them past
the version it names. So the flag conflates "needs a newer CLI" with at least one
other gate (entitlement, most likely), and its message can be stale. Treat it as a
hint worth investigating, not as evidence the pin is behind. What *does* prove a
stale pin is a diff of the catalogue between two CLI versions on one account, which
is what the fixture pair `CLAUDE_LIST_MODELS_2_1_219` / `_2_1_311` records.

## Design

### 1. New optional trait method

Add to `StandardCodingAgentExecutor` (`crates/executors/src/executors/mod.rs`), which
is `#[enum_dispatch]`ed over `CodingAgent`, so each agent implements it or inherits
the default:

The shape below is deliberately modelled on Codex's `model/list` response, since that's
the richest real-world source and every other agent's output projects onto it cleanly:

```rust
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct DiscoveredModel {
    /// Exact string to pass to the agent's `--model` (or equivalent).
    pub id: String,
    /// Human label for the UI. Falls back to `id` when the agent doesn't give one.
    pub display_name: Option<String>,
    /// One-line blurb, when the agent supplies one. Codex does; it feeds the
    /// searchable selector's secondary line and is matched against search input.
    pub description: Option<String>,
    /// Effort/reasoning levels this model supports, if the agent exposes them
    /// as a separate dimension. Empty means "not a separate dimension".
    pub effort_levels: Vec<String>,
    pub default_effort: Option<String>,
    pub is_default: bool,
}

/// Discover models from the installed agent. `Ok(None)` = this agent has no
/// discovery mechanism (use the static list). `Err` = discovery was attempted
/// and failed (use the static list, and log).
async fn discover_models(&self) -> Result<Option<Vec<DiscoveredModel>>, ExecutorError> {
    Ok(None)
}
```

Discovery runs against the **DEFAULT variant's `CodingAgent` instance**, not the bare
`BaseCodingAgent`, because the instance carries the profile's `env` overrides and base
command — which is exactly what determines model availability (`Opencode::compute_models_cache_key`
already encodes this insight).

Implementations to add:

- `Codex::discover_models` — `model/list` over the existing app-server JSON-RPC peer.
- `Opencode::discover_models` — spawn `opencode models`, parse `provider/model` lines.
  Optional upgrade: reuse the `GET /provider` path for display names + context windows.
- `ClaudeCode::discover_models` — `/v1/models` when an API key is resolvable, else `Ok(None)`.
- `CursorAgent::discover_models` — `cursor-agent --list-models`, once someone with the
  binary confirms the output format.
- `Droid`, `Gemini`, `QwenCode`, `Amp`, `Copilot` — inherit the default `Ok(None)`.
  Deliberately frozen on static lists; low usage doesn't justify the per-agent probing work.

### 2. Effort: discovered where the agent exposes it, hardcoded otherwise

How a model's reasoning depth is selected differs by agent:

- **Codex** — `supportedReasoningEfforts` / `defaultReasoningEffort` come back *from
  `model/list` itself*, per model, and differ between models (`gpt-5.1-codex-mini` offers
  only medium/high while `gpt-5.2-codex` offers low→xhigh). Fully discovered.
- **Claude Code** — selected through the `CLAUDE_CODE_EFFORT_LEVEL` env var, and
  discovered: the catalogue's `supportedEffortLevels` differs per model (Haiku reports
  none at all, so it gets no effort dimension). The env var accepts the full
  `low|medium|high|xhigh|max` set, so reported levels pass through verbatim. The
  hardcoded `low|medium|high` triple survives only for the REST fallback, which
  reports no effort information.
- **Cursor** — baked into the model ID (`claude-opus-4-8-thinking-high`), so
  `effort_levels` stays empty and the cross-product is already done for us.

So each executor's `discover_models` owns the mapping from (model, effort) to a concrete
`CodingAgent` config — discovering the effort *list* where it can, and falling back to a
small hardcoded rule where it can't. The hardcoded part changes on the order of once a
year, unlike model names.

### 3. Synthesize variants — do *not* add a model dimension to `ExecutorProfileId`

Two options were considered:

**(a) Synthesized variants (recommended).** At startup, turn each discovered
(model × effort) into a profile variant keyed by `canonical_variant_key`, e.g.
`OPUS_5_HIGH`, and merge it into the in-memory `ExecutorConfigs`. Nothing else changes:
`ExecutorProfileId { executor, variant }` keeps its shape, so no DB migration for
`ExecutorAction` rows, and the frontend selectors keep working — `compareProfileKeys`
in `frontend/src/utils/executor.ts` already sorts labels with effort-aware ordering,
which is exactly what synthesized keys need.

**(b) First-class `model` field on `ExecutorProfileId`.** Cleaner conceptually, but it
touches the DB-serialized executor actions, every selector component, and needs a
migration + backfill. Not worth it for this problem.

Recommend (a). Behavioural variants that aren't models (`DEFAULT`, `PLAN`, `ROUTER`)
stay in `default_profiles.json` untouched.

(December 2026: Codex's behavioural variants no longer name a model at all. With a
ChatGPT login, Codex 0.180 rejects the `gpt-5.x-codex` models they used to pin,
so they now take Codex's own default; see `codex-app-server.md`.)

### 4. Three layers, and a gotcha about `save_overrides`

Resolution order becomes:

```
bundled defaults (default_profiles.json)
  ⊕ discovered variants        ← new layer
  ⊕ user overrides (~/.../profiles.json)   ← still wins
```

**The gotcha:** `ExecutorConfigs::compute_overrides` diffs the current config against
`from_defaults()` and writes everything that differs to `profiles.json`. The frontend's
`PUT /config/profiles` sends the whole config back. If discovered variants are merged
naively into `executors`, the very next settings save would persist every discovered
model as a permanent user override — frozen forever, and immune to future discovery.
The mirror problem: `CannotDeleteBuiltInConfig` would fire if a model disappears from
the discovered list.

Fix: track discovery provenance and subtract it before computing overrides.

```rust
static DISCOVERED_VARIANTS: LazyLock<RwLock<HashSet<(BaseCodingAgent, String)>>> = ...;
```

`compute_overrides` skips any `(executor, variant)` in that set unless the user has
actually edited it (i.e. the current config differs from the discovered config, not just
from the bundled default). Reads (`get_coding_agent`, the profiles GET) continue to see
one merged map, so the frontend needs no change to function.

Also expose the set on the profiles API response so the UI can badge discovered entries
and hide the "delete" affordance on them.

### 5. Startup mechanics

In `ExecutorConfigs::load()` the discovery pass must **not** block LR startup:

1. Load bundled defaults + user overrides synchronously, exactly as today. LR is usable
   immediately with the static list.
2. Spawn a background task that, for each agent whose `get_availability_info()` is not
   `NotFound`, calls `discover_models()` with a per-agent timeout (~8s), all in parallel.
   Skipping unavailable agents avoids paying `npx` cold-start for agents the user
   doesn't have.
3. On completion, take the write lock on `EXECUTOR_PROFILES_CACHE`, merge, and update
   `DISCOVERED_VARIANTS`.
4. Notify the frontend so open selectors refresh (LR already has an SSE/msg-store path
   for config; otherwise a simple refetch on the existing profiles query).

### 6. Disk cache

Write discovery results to `models_cache.json` next to `profiles.json`
(`workspace_utils::assets`), keyed by agent + the same config-derived cache key
`Opencode::compute_models_cache_key` already computes, with a TTL (24h suggested).

- Startup reads the cache synchronously → the fresh model list is available at t=0 on
  every launch after the first.
- Discovery still runs in the background and updates the cache.
- Offline / agent-not-installed → last known good list, then the static fallback.

### 7. Searchable model selector (generic, all agents)

Discovered lists are large and unbounded — `opencode models` returns hundreds of entries
across every provider, and Codex's list grows every few weeks. A flat dropdown doesn't
scale, and rather than special-casing OpenCode, **every variant/model selector becomes
searchable**. Long lists will be the common case, so the generic solution is the right one.

The primitive already exists: `frontend/src/components/ui-new/primitives/SearchableDropdown.tsx`
is a Virtuoso-virtualized dropdown with a search input, highlight/keyboard handling,
per-item badge and icon slots. Hundreds of entries are a non-issue.

Work involved:

- Swap `VariantSelector.tsx`, `ConfigSelector.tsx`, `AgentSelector.tsx` and the chat-box
  selector (`ChatBoxBase.tsx` via `SessionChatBoxContainer` / `CreateChatBoxContainer`)
  over to `SearchableDropdown`, keeping `compareProfileKeys` as the sort for the
  *unfiltered* ordering.
- Match search input against display label **and** `description` (Codex supplies useful
  blurbs like "Codex-optimized flagship for deep and fast reasoning").
- Use the badge slot for provider (`opencode/`, `xai/`) and for a "discovered" marker.
- Keep the sorted, short static list as the pre-search default view so the common case
  (pick the obvious model) doesn't regress into "now I have to type".

No provider allow-list or filtering — search replaces the need for one, and any allow-list
would re-introduce exactly the hand-maintained staleness this whole design removes.

### 8. Manual refresh

Add `POST /config/agents/refresh-models` and a "Refresh models" button in agent
settings that forces a re-probe ignoring the TTL. This is the escape hatch for "a model
launched an hour ago and I don't want to restart LR".

## What this replaces

- Hand-maintained `CODEX` model presets in `default_profiles.json` — obsolete once
  `model/list` lands; the static entries survive only as the offline fallback.
- `.cursor/skills/update-cursor-agent-models` — removed. The
  `#[schemars(description = ...)]` model enumeration in `cursor.rs` it maintained was
  replaced by a generic description, since the authoritative list is now runtime.
- `.cursor/skills/update-opencode-models` — removed.
- `.cursor/skills/update-claude-code-models` — cut down and renamed
  `.cursor/skills/bump-claude-code-cli`. Discovery took over the model list; what is
  left is the deliberate CLI version pin, which stays a manual stability decision, plus
  an optional refresh of the static fallback list. The pin is the thing worth watching:
  discovery reflects what the *pinned* CLI can select, and the CLI resolves aliases, so
  a stale pin runs superseded models under the same "Opus" label.

## Rollout

1. Trait method + `DISCOVERED_VARIANTS` plumbing + `compute_overrides` fix, with the
   default `Ok(None)` impl everywhere. No behaviour change; static list still drives
   everything. Unit-test the override-subtraction logic.
2. Searchable selectors (§7). Independent of discovery and safe to ship on its own — the
   static lists are already long enough to benefit.
3. `Codex::discover_models` — highest value, lowest risk, reuses the existing app-server
   JSON-RPC peer, and verified working end to end.
4. `Opencode::discover_models` — needs step 2 shipped first, given list size.
5. Background pass + disk cache + manual refresh.
6. `ClaudeCode` API-key path; `CursorAgent` once the output format is confirmed.
7. `ClaudeCode` control-channel path, superseding the API-key path as the primary.

Steps 3–4 cover the two agents whose model churn is worst-behaved.

## As built

Deviations from the proposal above, all discovered during implementation:

- **Effort is discovered, not just hardcoded.** Codex returns
  `supportedReasoningEfforts` per model, and they genuinely differ
  (`gpt-5.1-codex-mini` offers only medium/high). The trait therefore has two hooks:
  `discover_models` returns metadata, and `config_for_model(model, effort)` lets each
  executor map a (model, effort) pair onto a concrete config — or reject it. Codex
  rejects `none`/`minimal`, which exist in the protocol enum but not in LR's config type.
- **Auth state is part of the cache key condition**, resolving the open question below in
  the affirmative. `ModelDiscovery { models, authenticated }`; unauthenticated results
  are used but never cached, so logging in re-probes instead of serving a day-old
  fallback list.
- **`cursor-agent` needs auth**, confirmed against the real binary. Detection is by
  message text, since the CLI exits zero either way. Matching is loose because the
  wording has already drifted between releases.
- **The frontend split is `utils/modelOptions.ts` (pure) + a thin `VariantSelector`.**
  Option building and search matching are pure functions, unit-tested directly;
  the component test stubs `SearchableDropdownContainer` and asserts on the props it
  receives, mirroring the `MessageList`/Virtuoso precedent.
- `variant_key` is run through `canonical_variant_key` so synthesized keys are fixed
  points of the normalisation `ExecutorConfigs::canonicalise` applies on load —
  otherwise a discovered key would be silently rewritten and stop matching its config.
- **Claude Code discovery does not need an API key** (added after the first pass; see
  below). The `list_models` control request is the primary path and the REST endpoint
  is the fallback, not the reverse. The probe spawns the pinned CLI with
  `-p --input-format stream-json --output-format stream-json --verbose
  --no-session-persistence`, writes one control request, reads the matching
  `control_response`, and kills the child — answered in well under a second on a warm
  CLI. It deliberately does *not* reuse `build_command_builder`: the session flags
  (`--permission-prompt-tool`, `--permission-mode`, `--model`) are irrelevant to a
  catalogue query, and `--model` would be circular. `--no-session-persistence` keeps
  the probe from leaving a transcript behind on every LR startup. The probe carries its
  own timeout, smaller than the outer per-agent budget, so a hang still leaves room for
  the REST fallback instead of consuming the whole slot.

  Verified against the pinned CLI: 6 selectable models expand to 26 unique variants,
  every synthesized key is a fixed point of `canonical_variant_key`, and every `value`
  the catalogue reports — including the `default` sentinel and bracketed forms like
  `opus[1m]` — is accepted by `--model` and resolves to the advertised `resolvedModel`.
  The `default` entry is safe because `expand_variants` already refuses any key that
  normalises to `DEFAULT`, and the effort suffix keeps these distinct anyway
  (`DEFAULT_HIGH`). Note `canonical_variant_key` splits digit/letter boundaries, so
  `opus[1m]` keys as `OPUS_1_M_*`; harmless, since the UI renders
  `DiscoveredVariant::label` rather than the key.
- **The per-agent timeout is 45s, not the ~8s in §5.** A cold `npx` fetch of a pinned
  CLI dominates the first probe and 8s was not enough for it. Agents are probed
  concurrently, so this bounds the whole pass rather than summing.
- §5 item 4 (notify the frontend when a background pass finishes) and §8's refresh
  button were both initially unbuilt. Superseded — see "Revision 2" below, which
  removes the background pass entirely and makes the button the only trigger.

## Revision 2: discovery is a manual action

§5's background probe is gone. Startup no longer spawns an agent CLI at all; it reads
the models file and applies it. Discovery runs only when you ask, from
**Settings → Agents → Check for new models**.

The reasoning: an automatic pass means the model list changes under you at launch, with
no record of what changed and nothing to revert to. Making it explicit turns the file
into something you can read, diff, and keep in version control — the same property the
rest of LR's config has. The cost is accepting that a newly released model does not
appear until you ask for it, which is the intended trade.

### The flow

1. `GET /api/agents/models/discover/ws` — connecting starts the run. `run_discovery`
   probes installed agents concurrently and narrates progress as `DiscoveryEvent`
   frames, ending with a terminal `Summary` (or `Failed`).
2. The result is staged in a process-wide `PENDING` slot. **Nothing is written to disk
   and nothing becomes selectable yet.** The summary carries a `run_id`.
3. `POST /api/agents/models/apply` with that `run_id` renames the existing file to
   `models_cache.<UTC timestamp>.json`, writes the new one, and merges the variants
   into the live profile cache. `POST .../discard` drops it, touching nothing.

Frames are bare `DiscoveryEvent` JSON rather than the `LogMsg` envelope the other
sockets use: `LogMsg::Stdout` would nest the event as a JSON *string* inside JSON,
forcing the client to parse twice and discarding the ts-rs type.

### Decisions worth recording

- **Reverting is a rename, not a restore path.** The old file is moved aside rather
  than copied, so recovery is `mv models_cache.20261008T033728Z.json
  models_cache.json` — no bespoke restore code to get wrong. Timestamps are
  `%Y%m%dT%H%M%SZ` because colons are illegal in Windows filenames.
- **Skipped and failed agents keep their existing entries.** The run starts from the
  file on disk rather than from empty, so an agent that is uninstalled, logged out, or
  times out is reported as such and its models are carried over. Otherwise one offline
  agent would silently delete its own model list.
- **The diff keys on the variant key, not the label.** A relabelled model
  (`Opus High` → `Opus (1M context) High`) is unchanged, because saved configs refer to
  the key. Reporting it as added-and-removed would imply the user's selection broke.
- **A run where every agent failed still reads as a no-op**, not as success. `is_noop`
  is computed from adds and removes, and the per-agent `error` fields drive a separate
  warning before the user commits.
- **The TTL, the `config_key` freshness check, and `entry_is_fresh` are gone.** They
  existed to decide whether an automatic pass should re-probe. With no automatic pass
  there is nothing to decide, and keeping them would mean an unrelated profile edit
  could silently discard the file.
- **Apply invalidates `DISCOVERED_MODELS_QUERY_KEY` and the profiles query**, which
  closes the §5-item-4 gap: the only moment the list can change is now a user action,
  so there is a definite point at which to refetch.

### Verified end to end

Against a real server: startup logged `Loaded 64 model variant(s) for 3 agent(s)` with
zero probes; a run narrated 5 probes and 4 skips and staged 64 additions; apply wrote
the file and renamed the previous one; re-applying the same `run_id` was rejected; a
second run correctly reported "no changes" and previewed its backup path; discard left
both files untouched.

## Observability

Discovery fails *soft* by design — every failure path falls through to the cache, then
the REST/static fallback — which makes it quiet. These are the handles for working out
what it actually did.

**The run log in the UI is the primary handle.** Settings → Agents streams every probe
as it happens, which is the point of making discovery manual: you watch it, then decide.
Levels map to colour, so a logged-out agent or a timeout is visible without opening a
terminal.

```
CLAUDE_CODE: probing for available models…
GEMINI: not installed — skipping, existing entry kept
CLAUDE_CODE: 6 model(s) → 26 selectable variant(s)
CURSOR_AGENT: no discovery support — static list stands
Done — 64 added, 0 removed.
```

**Logs.** `crates/server/src/main.rs` interpolates `RUST_LOG` as a bare *level* into a
fixed per-crate filter, so use `RUST_LOG=debug`; a directive-style value such as
`RUST_LOG=executors=debug` is spliced into `server=executors=debug` and will not work.
At `info`, startup states what it loaded and from where — and, because nothing probes at
startup, that is all you get until you run discovery:

```
Loaded 64 model variant(s) for 3 agent(s) from /home/you/.local/share/vibe-kanban/models_cache.json
No discovered models on file (…); using the bundled model list. Use Settings → Agents → Check for new models to probe.
Previous model list moved to /home/you/.local/share/vibe-kanban/models_cache.20261008T033728Z.json
Applied discovered models for 3 agent(s)
Claude Code reports 1 model(s) requiring a newer CLI than the pinned one: Fable 5.1 (disabled)
```

Paths in these messages go through `tidy_for_display`, which resolves the
`crates/utils/../../dev_assets` traversal a dev build would otherwise print — they are
meant to be copy-pasteable, since renaming one is how you revert.

At `debug` you additionally get "does not support model discovery" and —
for Claude Code — the CLI's own explanation of a failed probe, drained from its stderr
and bounded to `PROBE_STDERR_LOG_LIMIT`:

```
Claude Code exited before accepting the request (Broken pipe); stderr: Invalid API key · Please run /login
```

That last one matters because the probe is otherwise mute: a logged-out CLI, a CLI too
old to know `list_models`, and a bad `base_command_override` are indistinguishable from
"no models" without it. `probe_failure_message` is pure and unit-tested, including the
distinction between an empty stderr pipe and one that could not be drained.

**Cache location differs by build type** (`workspace_utils::assets::asset_dir`), which
is a recurring source of confusion when a dev build appears to ignore a cache you just
edited:

| Build | Path |
|---|---|
| release | `~/.local/share/vibe-kanban/models_cache.json` (platform data dir) |
| dev (`debug_assertions`) | `<repo>/dev_assets/models_cache.json` |

Delete the relevant file to fall back to the bundled list; rename a timestamped backup
over it to revert to an earlier one.

**Direct inspection**, bypassing LR's startup entirely:

```bash
# Catalogue plus the full variant expansion, against the pinned CLI
cargo test -p executors --lib claude::tests::live -- --ignored --nocapture

# Raw protocol, no LR at all
echo '{"type":"control_request","request_id":"r1","request":{"subtype":"list_models"}}' \
  | npx -y @anthropic-ai/claude-code@2.1.311 -p --input-format stream-json \
      --output-format stream-json --verbose --no-session-persistence
```

The ignored live tests are the regression check to run when bumping the pinned CLI,
since that is when the response shape is most likely to have moved.

## Surviving agent drift

Every parser here reads output we don't control, from CLIs that ship weekly. The
testing strategy assumes drift is certain and aims to make it **loud, local and
non-destructive** rather than to prevent it.

### Fixtures are captured, not invented

`crates/executors/src/model_discovery/fixtures.rs` holds verbatim output from live
probes, each annotated with the pinned CLI version and capture date. Provenance
matters: without it a failing parser test can't be told apart from a stale fixture.
When an agent changes shape, **add a fixture beside the old one** rather than editing
it, so we keep evidence of what each release actually emitted.

Capturing the real thing has already paid for itself twice:

- **cursor-agent's format was wrong in the code.** Once the account was logged in, the
  real output turned out to be `id - Human Label` under an `Available models` header —
  but the parser dropped any line containing whitespace, so it found **zero** models and
  reported "no discovery support". Fixed, and verified live: **256 models** now
  discovered. The fixture preserves two quirks that only reality produces —
  `grok-4.7-low-fast`'s label ends in two U+200B zero-width spaces, and `Grok 4.7  Low`
  carries a double space where an effort suffix was interpolated.
- **ANSI escapes leaked into model ids.** A divergence test caught that a coloured
  listing would yield an id containing escape bytes, which would then be passed to
  `--model` verbatim and fail looking like "that model doesn't exist". `strip_ansi` now
  runs ahead of both line parsers; `NO_COLOR` is a request, not a guarantee.

### Per-entry parsing, so one bad model doesn't cost the list

Both JSON parsers deserialise `Vec<serde_json::Value>` and convert entry by entry. With
a strongly-typed vec, a single entry in an unrecognised shape — a renamed field, a
numeric id, a new variant — fails the whole response, and the user silently drops to
the static list with no indication why. Per-entry parsing degrades to "that one is
skipped and counted", with a `warn` naming how many were dropped.

### `expand_variants` is the choke point

Every agent's parser feeds into it, so the invariants that protect the rest of LR are
enforced there once rather than in each parser:

| Guard | Why |
|---|---|
| Reject ids that normalise to an empty key | an empty variant key is unselectable and collides with the next one |
| Never emit the key `DEFAULT` | `DEFAULT` is the one key the profile layer requires; a discovered variant taking it over would hijack the fallback config |
| Dedupe post-normalisation collisions, first wins | `foo.bar` and `foo-bar` both key as `FOO_BAR`; two variants sharing a key makes selection ambiguous |
| Blank effort levels collapse to no-effort | an agent emitting `["", " "]` must still yield a usable model, not variants keyed `OPUS_` |
| Cap at `MAX_VARIANTS_PER_AGENT` (500) | blast radius: a provider returning thousands, or a parser misreading prose as ids, degrades to a truncated list with a loud log instead of flooding the selector and the file. Real data already reaches 256 (cursor-agent), so the cap has roughly 2× headroom |

Claude Code additionally filters effort levels to the set its own
`CLAUDE_CODE_EFFORT_LEVEL` validator accepts. The catalogue and the validator are
separate code paths in the CLI; passing a level the validator rejects would silently run
at the default effort while LR's UI claimed otherwise.

### The shape of the tests

Per parser: one test against the real fixture, then divergence tests for unknown fields
(must be ignored), a malformed entry among good ones (must not lose the good ones), a
retyped field, a wholly foreign payload, and an empty response. The consistent rule in
the assertions is **losing models is acceptable, inventing them is not** — an empty list
means `Ok(None)` and the static list stands, which is recoverable; a fabricated id
produces a variant that fails only when the user tries to run it.

Ignored live tests (`-- --ignored`) probe the real CLIs and are the regression check to
run when bumping a pinned version, which is when shapes actually move. Five exist, one
per discovery path plus a deliberately-failing probe.

## Open questions

- ~~Does `cursor-agent --list-models` have a machine-readable mode, and what does the
  success path look like?~~ Resolved. No machine-readable mode (`--output-format json`
  applies only to `--print`), and the logged-in format is `id - Human Label`, captured
  as a fixture and verified live at 256 models.
- ~~Claude Code discovery only engages with an `ANTHROPIC_API_KEY`.~~ Resolved: the
  control channel lists models under any credentials. Two things remain unverified.
  First, the behaviour when the CLI is logged out — the probe treats any non-success as
  `Ok(None)`, which is the safe direction, but the actual response was never observed.
  Second, how far back `list_models` exists; it is present in 2.1.219 and in the now-pinned
  2.1.311, and an
  older CLI reached via `base_command_override` falls through to the REST path.
