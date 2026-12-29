---
name: update-claude-code-models
description: Update vibe-kanban's pinned Claude Code CLI version and its static fallback model presets. Use when the user mentions updating Claude Code models, adding new Anthropic models, bumping the pinned CLI, or when new Claude model versions are released.
---

# Update Claude Code Models

This skill documents how to update vibe-kanban's Claude Code executor to support new models.

## Read this first: models are discovered at runtime

**You usually do not need to add a model preset by hand.** At startup LR asks the
pinned CLI for its selectable catalogue via a `list_models` control request
(`ClaudeCode::discover_models` in `crates/executors/src/executors/claude.rs`) and
synthesizes profile variants from the answer. This works for OAuth subscribers and API
key users alike, so a newly released model appears on the next LR launch with no code
change. See `docs/design/runtime-model-discovery.md`.

What that leaves for this skill:

1. **The pinned CLI version** — still a manual stability decision, and now the main
   thing gating model availability (see below). This is the common reason to run this
   skill.
2. **The static fallback presets** in `default_profiles.json` — used only when the CLI
   cannot be probed at all (not installed, or an override points at a CLI too old to
   know `list_models`). Worth refreshing occasionally, but it is no longer what most
   users see.

### The pin is the model gate

A stale pin serves stale models, and runtime discovery does not save you from it.
Measured on one account on 2026-11-14, bumping 2.1.219 → 2.1.311:

| alias | resolves to on 2.1.219 | on 2.1.311 |
|---|---|---|
| `default` / `opus` | `claude-opus-5` | `claude-opus-5-5` |
| `sonnet` | `claude-sonnet-5` | `claude-sonnet-5-5` |
| `haiku` | `claude-haiku-4-5-20251001` | `claude-haiku-5-5` |

Alias resolution lives in the CLI, so **the pin decides which model an alias runs**.
This is the main reason to bump, and it is invisible without a before/after diff —
both catalogues just say "Opus". The fixture pair `CLAUDE_LIST_MODELS_2_1_219` /
`_2_1_311` in `crates/executors/src/model_discovery/fixtures.rs` is that diff,
preserved.

The `disabled` / `cc-update-required-*` flag is a **weaker** signal than it looks.
LR drops those entries and logs:

```
Claude Code reports 1 model(s) requiring a newer CLI than the pinned one: Fable 5.1 (disabled)
```

But the `Fable 5.1 (disabled)` entry asking for "2.1.255+" comes back identical on
2.1.219, 2.1.311 *and* 2.1.325 — so it is not purely version-gated (entitlement is
the likely other factor) and its stated floor can be wrong. Investigate it; don't
bump on it alone, and don't expect the bump to clear it.

To see the current catalogue directly:

```bash
cargo test -p executors --lib claude::tests::live -- --ignored --nocapture
```

Run it before and after a pin bump — it is also the regression check that the
control-channel response shape hasn't moved.

## How Claude Code Models Work in LR

The Claude Code CLI version is **pinned** in `crates/executors/src/executors/claude.rs` in the `base_command()` function:

```rust
fn base_command(claude_code_router: bool) -> &'static str {
    if claude_code_router {
        "npx -y @musistudio/claude-code-router@X.Y.Z code"
    } else {
        "npx -y @anthropic-ai/claude-code@X.Y.Z"
    }
}
```

LR invokes this CLI in headless mode (`-p`) and passes the model via `--model`.

### Pin a known-good CLI version; pass full model IDs

The pinned CLI version is both a **stability** choice and a model-availability
gate. There is no client-side allow-list on *full* IDs — an older CLI will run a
model released after it, since the ID goes straight through to the API (verified:
CLI `2.1.32` runs `claude-opus-4-8` and `claude-sonnet-4-6`). But **aliases are
resolved by the CLI**, not the API (see the table above), and discovery returns
aliases, so in practice the pin selects the model.

Because of this, **prefer pinning full model IDs** (e.g. `claude-opus-5-5`) in
the static profiles rather than aliases like `"opus"`/`"sonnet"`. Aliases resolve
to whatever the **pinned CLI** considers latest, so on an older pin an alias
silently selects an old model. Full IDs are explicit and stable.

> Do **not** assume newer CLI versions are drop-in compatible. Anthropic does
> not follow strict semver here; e.g. `2.1.32` and `2.1.175` differ in
> behavior. Bump the CLI only deliberately, and re-test, rather than chasing
> "latest".

## Step 1: Find the new model's API ID

> Only needed for the static fallback list. If the model already shows up in the live
> catalogue check above, discovery handles it and you can skip to Step 3.

Look up the exact API model ID (e.g. on the Anthropic docs / model pages).
Recent IDs follow `claude-<family>-<major>-<minor>`, e.g. `claude-opus-4-8`,
`claude-sonnet-4-6`.

## Step 2: Add / update profiles in `default_profiles.json`

Under `executors.CLAUDE_CODE`, add a profile keyed in SCREAMING_SNAKE_CASE.
Use the **full model ID**:

```json
"OPUS_4_8_HIGH": {
  "CLAUDE_CODE": {
    "model": "claude-opus-4-8",
    "dangerously_skip_permissions": true,
    "env": {
      "CLAUDE_CODE_EFFORT_LEVEL": "high"
    }
  }
}
```

### Effort / thinking levels

Adaptive-thinking models (Opus 4.6+, Sonnet 4.6) control reasoning depth via an
**effort level**, not a token budget. The `--effort` CLI flag does not exist on
older pins (e.g. `2.1.32`), but the `CLAUDE_CODE_EFFORT_LEVEL` environment
variable works across versions. Set it through the profile `env` map (applied
to the spawned process via `CmdOverrides`). Accepted env values: `low`,
`medium`, `high`, `xhigh`, `max`.

### UI labels

Profile keys are displayed via `toPrettyCase()` (`frontend/src/utils/string.ts`).
Underscores become spaces and consecutive numeric segments are joined with dots,
so `OPUS_4_8_HIGH` renders as **"Opus 4.8 High"**. Keys cannot contain literal
dots — they are normalized to SCREAMING_SNAKE_CASE by `canonical_variant_key`
when profiles load.

### UI ordering — keep model/variant lists sorted

The order in `default_profiles.json` does **not** control UI order (profiles
deserialize into a Rust `HashMap`). The frontend sorts these lists via shared
helpers in `frontend/src/utils/executor.ts`:

- `compareProfileKeys(a, b)` — DEFAULT first, then by displayed label
  (`toPrettyCase`), with effort-aware ordering so `LOW/MEDIUM/HIGH/...` sort
  low → high (not alphabetically).
- `getExecutorOptions(profiles)` and `getVariantOptions(executor, profiles)`.

Any UI list of executors/variants/models MUST sort through one of these. Never
render `Object.keys(profiles)` directly into a dropdown, and never use a bare
`.sort()` (it mis-orders effort levels). Picking effort suffixes like
`_LOW/_MEDIUM/_HIGH` lets the comparator order them intuitively. After adding
presets, verify the task chat box variant dropdown shows them sorted.

## Step 3: Bump the pinned CLI version

Do this when you need a newer CLI's behaviour, or — the usual reason — because
aliases on the current pin are resolving to superseded models.

```bash
npm view @anthropic-ai/claude-code dist-tags --json   # stable lags latest; prefer stable
```

Pin the **`stable`** tag's version, not `latest`. Edit `base_command()` in
`crates/executors/src/executors/claude.rs`, then do all three of these:

1. **Diff the catalogue** across old and new pin on the same account, and record
   the new capture as a fixture *beside* the old one (`CLAUDE_LIST_MODELS_<ver>`),
   with a doc comment listing what moved. The raw probe command is in
   `docs/design/runtime-model-discovery.md`. This is the only way to see an alias
   quietly changing targets.
2. **Smoke-test LR's actual flag set**, not just `-p --model`. 92 versions is a lot
   of flag drift, and a removed flag is a startup failure for every task:
   ```bash
   printf '%s\n' '{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Reply with exactly: OK"}]}}' \
     | npx -y @anthropic-ai/claude-code@<NEW> -p --permission-prompt-tool=stdio \
         --dangerously-skip-permissions --model sonnet --verbose \
         --output-format=stream-json --input-format=stream-json \
         --include-partial-messages --replay-user-messages --no-session-persistence
   ```
   Expect a `system/init` naming the resolved model, then `assistant` and
   `result/success`. An auth error here still proves the flags parse.
3. **Note any entry that disappeared.** 2.1.311 dropped `opus[1m]`, which means the
   `OPUS_1_M_*` variants vanish from discovery; anyone with one saved falls back.

## Step 4: Verify Changes

```bash
# Check Rust compiles
cargo check -p executors

# Catalogue parsing + probe command shape
cargo test -p executors --lib claude::tests

# Frontend type/lint (if you touched toPrettyCase or types)
pnpm run check && pnpm run lint
```

Manual smoke test that an old pin still runs a new model:

```bash
echo "Reply with exactly the model id you are running, nothing else." \
  | npx -y @anthropic-ai/claude-code@2.1.32 -p --model claude-opus-4-8 \
    --verbose --output-format=stream-json
```

The `init` event should report the requested `model`.

## Differences from Cursor Agent Skill

| Aspect | Cursor Agent | Claude Code |
|--------|-------------|-------------|
| Primary update action | Run `cursor-agent --list-models`, update `#[schemars]` description and profiles | Bump the pin when its aliases resolve to superseded models (diff the catalogue) |
| Runtime discovery | `cursor-agent --list-models` (needs auth) | `list_models` control request (any credentials) |
| Model resolution | Exact IDs from `--list-models` | Aliases and full IDs from the catalogue, passed straight to the API |
| CLI version role | n/a | Stability pin, and the gate on which models the catalogue offers. Bump deliberately, not to "latest" |
| Thinking depth | Model variant (`-high`, `-max`) | `CLAUDE_CODE_EFFORT_LEVEL` env in profile |

## Files Changed

1. `crates/executors/src/executors/claude.rs` — `base_command()`, when deliberately bumping the pinned CLI version. Usually the only change needed.
2. `crates/executors/default_profiles.json` — the static fallback `CLAUDE_CODE` profiles (full model IDs + effort env). Only reached when the CLI can't be probed.
