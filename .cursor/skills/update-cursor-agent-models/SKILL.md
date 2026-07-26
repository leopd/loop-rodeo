---
name: update-cursor-agent-models
description: Update vibe-kanban's Cursor Agent model selection when new models are available. Use when the user mentions updating models, adding new Cursor models, or when cursor-agent has new model options.
---

# Update Cursor Agent Model Selection

This skill documents how to update vibe-kanban's Cursor Agent executor to support new models from `cursor-agent`.

## Step 0: Skip Entirely If `cursor-agent` Is Not Installed

This whole skill depends on introspecting the live model list from the
`cursor-agent` CLI. If that binary is not installed in the current environment,
**do not proceed** — abort the update.

```bash
command -v cursor-agent || echo "cursor-agent NOT installed"
```

If `cursor-agent` is not found, **skip this skill entirely**. Do **not**:

- guess, fabricate, or hand-copy model IDs from memory or other sources,
- edit `cursor.rs` or `default_profiles.json` for Cursor,
- infer new models from the Claude Code / OpenCode updates.

The skill explicitly requires copying model IDs verbatim from
`cursor-agent --list-models` (see Step 1 and "Model Naming Conventions"), so
without the binary there is no safe source of truth. Tell the user the update
was skipped because `cursor-agent` isn't installed, and stop.

## Step 1: Introspect Available Models

Run either command to get the current list of available models:

```bash
cursor-agent --list-models
# or
cursor-agent models
```

This outputs model IDs and display names. Note the exact model ID strings (e.g., `claude-opus-4-7-thinking-high`).

## Step 2: Update the Schema Description

Edit `crates/executors/src/executors/cursor.rs` and update the `#[schemars(description = "...")]` annotation on the `model` field (around line 43-45).

The description should be a comma-separated list of all available model IDs. This description appears as helper text in the UI.

```rust
#[serde(default, skip_serializing_if = "Option::is_none")]
#[schemars(
    description = "auto, composer-2-fast, composer-2, ... (all model IDs)"
)]
pub model: Option<String>,
```

## Step 3: Regenerate TypeScript Types and JSON Schemas

```bash
pnpm run generate-types
```

This regenerates:
- `shared/types.ts` - TypeScript types
- `shared/schemas/cursor_agent.json` - JSON schema used by the UI form

## Step 4: Update Default Profiles

Edit `crates/executors/default_profiles.json` and update the `CURSOR_AGENT` section.

Each preset configuration uses this format:

```json
"PROFILE_NAME": {
  "CURSOR_AGENT": {
    "force": true,
    "model": "exact-model-id"
  }
}
```

Key considerations:
- Profile names are SCREAMING_SNAKE_CASE (displayed via `toPrettyCase()` in UI)
- Model IDs must exactly match output from `cursor-agent --list-models`
- Add new models, update renamed models, remove deprecated ones

## Step 5: Understand UI Display Ordering (and keep lists sorted)

The order presets appear in `default_profiles.json` does **NOT** control the UI
order: profiles are deserialized into a Rust `HashMap`
(`ExecutorConfig.configurations` in `crates/executors/src/profile.rs`), so
serialization order is non-deterministic. Every UI list must therefore be
sorted client-side.

**Shared sorting helpers** live in `frontend/src/utils/executor.ts`:

- `compareProfileKeys(a, b)` — the canonical comparator. Sorts **DEFAULT first**,
  then by the **displayed label** (`toPrettyCase`), with **effort-aware
  ordering** so trailing `Low/Medium/High/Max/...` segments order low → high
  instead of alphabetically (High, Low, Medium).
- `getExecutorOptions(profiles)` — sorted executor list.
- `getVariantOptions(executor, profiles)` — sorted variant list.

**Rule:** any place that renders executors, variants, or model presets as a
list/dropdown MUST sort via one of these helpers. Do **not**:

- render `Object.keys(...)` / `Object.entries(...)` of profiles directly, or
- use a bare `.sort()` (that sorts the raw SCREAMING_SNAKE_CASE key, which
  mis-orders effort levels and ignores `toPrettyCase`).

Known selector sites that must stay sorted (non-exhaustive): the task chat box
(`ChatBoxBase.tsx` via `SessionChatBoxContainer` / `CreateChatBoxContainer`),
`VariantSelector.tsx`, `ConfigSelector.tsx`, `AgentSelector.tsx`,
`OnboardingDialog.tsx`, and the settings panels
(`GeneralSettingsSection.tsx`, `AgentsSettingsSection.tsx`,
`AgentConfigTree.tsx`, legacy `AgentSettings.tsx`).

After adding/renaming presets, sanity-check the task-creation chat box variant
dropdown actually shows them in sorted order.

Practical implication for naming: choose the SCREAMING_SNAKE_CASE **preset
name** so its pretty label sorts where you want; the `model` value and JSON
position are irrelevant to ordering.

## Step 6: Verify Changes

```bash
# Validate JSON syntax
python3 -c "import json; json.load(open('crates/executors/default_profiles.json'))"

# Check Rust compiles
cargo check -p executors

# Check frontend types
pnpm run frontend:check
```

## Model Naming Conventions

Cursor Agent model IDs follow patterns:

| Pattern | Example | Notes |
|---------|---------|-------|
| Claude Opus/Sonnet | `claude-opus-4-7-high` | Version + effort level |
| Claude Thinking | `claude-opus-4-7-thinking-high` | `-thinking-` suffix |
| GPT | `gpt-5.4-medium` | Version + effort level |
| GPT Fast | `gpt-5.4-medium-fast` | `-fast` suffix |
| Codex | `gpt-5.3-codex-high` | `-codex-` in name |
| Composer | `composer-2.5-fast` | Internal Cursor model |

Effort levels: `low`, `medium`, `high`, `xhigh`, `max`

`-thinking` (or `-thinking-` infix) selects extended-thinking variants. Naming is
inconsistent across families: Claude uses `claude-opus-4-8-thinking-high`, but the
older `claude-4.6-*` family uses a `-thinking` suffix (`claude-4.6-opus-high-thinking`).
Always copy IDs verbatim from `cursor-agent --list-models`.

## Claude Code Models

The `claude` (Claude Code) executor is different from Cursor Agent:

- There is **no** `claude --list-models` command. The `--model` flag accepts an
  alias (`sonnet`, `opus`) that resolves to the latest, or a full model name
  (e.g. `claude-sonnet-4-6`).
- `crates/executors/src/executors/claude.rs` has a free-form `model: Option<String>`
  with no enumerated `#[schemars(description = ...)]` list, so there is nothing to
  update there for new models.
- In `default_profiles.json`, the only `CLAUDE_CODE` model preset is `OPUS` using
  the `opus` alias. Because aliases auto-resolve to the latest model, Claude Code
  generally needs **no change** when Anthropic ships a new model. Only add a preset
  if you want to pin a specific full model name.

## Files Changed

1. `crates/executors/src/executors/cursor.rs` - Schema description
2. `crates/executors/default_profiles.json` - Preset configurations  
3. `shared/schemas/cursor_agent.json` - Regenerated automatically
