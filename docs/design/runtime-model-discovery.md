# Design: Runtime model discovery

Status: implemented (see "As built" at the end for deviations)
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

That list goes stale every few weeks and is maintained by running agent skills
(`.cursor/skills/update-{claude-code,cursor-agent,opencode}-models`) against the repo
and shipping a new VK release. Users on an older VK cannot select a model that their
locally-installed agent already supports.

Goal: **discover the model list from the installed agents at runtime**, once per VK
launch, and fall back to the bundled static list when discovery isn't possible.

## Key constraint discovered while surveying

Model discovery is *not* uniform across agents. Verified on this machine:

| Agent | Discovery mechanism | Verified |
|---|---|---|
| `CODEX` | `codex app-server` JSON-RPC method **`model/list`** (v2 API). Returns `{id, model, displayName, description, supportedReasoningEfforts[], defaultReasoningEffort, isDefault}` per model | ✅ ran it live against pinned `@openai/codex@0.86.0` |
| `OPENCODE` | `opencode models` → `provider/model` lines. Richer: the local server VK already spawns (`opencode serve`) exposes `GET /provider`, which returns display names **and** context windows — VK already parses this in `executors/opencode/models.rs` | ✅ `opencode models` works |
| `CLAUDE_CODE` | **No** `--list-models` / `models` subcommand exists. `--model` accepts an alias (`fable`, `opus`, `sonnet`) or a full ID, passed straight through to the API with no client-side allow-list | ✅ confirmed via `claude --help` |
| `CURSOR_AGENT` | `cursor-agent --list-models` — **requires authentication** | ⚠️ binary installed and run: logged out it replies `Error: Authentication required. Run 'agent login'...` and **still exits zero**, so the exit status can't be used to detect it. The success-path output format remains unverified |
| `DROID`, `GEMINI`, `QWEN_CODE`, `AMP`, `COPILOT` | none investigated — **explicitly out of scope**, these stay frozen on their static lists | — |

So the design must treat discovery as an **optional, per-agent capability with a
static fallback**, not as a uniform replacement for `default_profiles.json`.

### Codex is the best case, and it reuses plumbing VK already has

`codex app-server` is already how VK drives Codex (`executors/codex.rs:287` spawns it;
`executors/codex/jsonrpc.rs` holds the `JsonRpcPeer`). Adding discovery means one extra
request on a short-lived connection — no new transport, no output parsing.

Verified live, unauthenticated (no `~/.codex/auth.json` on this machine):

```
→ {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"vk","version":"0.0.1"}}}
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
  list is genuinely live and will pick up new models without a VK release. This is
  exactly the property we're after.
- The response is paginated (`limit` / `cursor` / `nextCursor`) — follow the cursor.

### Claude Code specifically

Because Claude Code has no list command, its options are, in preference order:

1. `GET https://api.anthropic.com/v1/models` when `ANTHROPIC_API_KEY` is present in
   the agent's resolved env. Gives exact IDs + display names.
2. Aliases (`opus`, `sonnet`, `fable`). These resolve to the latest model of each
   family *at the pinned CLI's discretion*, so they never go stale in the "new model
   released" sense — but the existing skill deliberately prefers full IDs because an
   old pinned CLI can silently resolve an alias to an old model.
3. Static bundled list (today's behaviour).

Most VK users are OAuth/subscription users with no `ANTHROPIC_API_KEY`, so in practice
Claude Code will usually land on (2)/(3). This is the main reason the static layer
cannot be deleted.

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
- **Claude Code** — `CLAUDE_CODE_EFFORT_LEVEL` env var (`low|medium|high|xhigh|max`);
  hardcoded, since there's nothing to query.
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

In `ExecutorConfigs::load()` the discovery pass must **not** block VK startup:

1. Load bundled defaults + user overrides synchronously, exactly as today. VK is usable
   immediately with the static list.
2. Spawn a background task that, for each agent whose `get_availability_info()` is not
   `NotFound`, calls `discover_models()` with a per-agent timeout (~8s), all in parallel.
   Skipping unavailable agents avoids paying `npx` cold-start for agents the user
   doesn't have.
3. On completion, take the write lock on `EXECUTOR_PROFILES_CACHE`, merge, and update
   `DISCOVERED_VARIANTS`.
4. Notify the frontend so open selectors refresh (VK already has an SSE/msg-store path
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
launched an hour ago and I don't want to restart VK".

## What this replaces

- Hand-maintained `CODEX` model presets in `default_profiles.json` — obsolete once
  `model/list` lands; the static entries survive only as the offline fallback.
- `.cursor/skills/update-cursor-agent-models` — obsolete for the profile list; the
  `#[schemars(description = ...)]` model enumeration in `cursor.rs` should be replaced
  by a generic description, since the authoritative list is now runtime.
- `.cursor/skills/update-opencode-models` — obsolete.
- `.cursor/skills/update-claude-code-models` — **still needed**, reduced in scope to
  (i) maintaining the static fallback list and (ii) the deliberate CLI version pin,
  which remains a manual stability decision.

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

Steps 3–4 cover the two agents whose model churn is worst-behaved.

## As built

Deviations from the proposal above, all discovered during implementation:

- **Effort is discovered, not just hardcoded.** Codex returns
  `supportedReasoningEfforts` per model, and they genuinely differ
  (`gpt-5.1-codex-mini` offers only medium/high). The trait therefore has two hooks:
  `discover_models` returns metadata, and `config_for_model(model, effort)` lets each
  executor map a (model, effort) pair onto a concrete config — or reject it. Codex
  rejects `none`/`minimal`, which exist in the protocol enum but not in VK's config type.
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

## Open questions

- Does `cursor-agent --list-models` have a machine-readable mode? Checked the help
  output: `--output-format json` applies only to `--print`, so no. The parser is written
  defensively against a plain-text list, but the success-path format is still unverified
  because the account here isn't logged in.
- Claude Code discovery only engages with an `ANTHROPIC_API_KEY`. For OAuth subscribers
  it returns `Ok(None)` and the static list stands — worth revisiting if a
  subscription-friendly listing path appears.
