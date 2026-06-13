---
name: update-cursor-agent-models
description: Update vibe-kanban's Cursor Agent model selection when new models are available. Use when the user mentions updating models, adding new Cursor models, or when cursor-agent has new model options.
---

# Update Cursor Agent Model Selection

This skill documents how to update vibe-kanban's Cursor Agent executor to support new models from `cursor-agent`.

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

## Step 5: Understand UI Display Ordering

The order presets appear in `default_profiles.json` does **NOT** control the UI
order. Two reasons:

1. Profiles are deserialized into a Rust `HashMap`
   (`ExecutorConfig.configurations` in `crates/executors/src/profile.rs`), so
   serialization order is non-deterministic.
2. The task-creation chat box sorts variants in
   `frontend/src/utils/executor.ts` (`getVariantOptions`): **DEFAULT first, then
   alphabetically** by preset name via `localeCompare`.

Practical implication: to influence the displayed order, choose the
SCREAMING_SNAKE_CASE **preset name** so it sorts where you want alphabetically.
The `model` value and JSON position are irrelevant to ordering. Example:
`OPUS_4_8` sorts before `OPUS_4_8_THINKING`, and both sort after `GPT_5_5`.

Note: the settings panels (`AgentsSettingsSection.tsx`, legacy
`AgentSettings.tsx`) render `Object.keys(...)` without sorting, so their order is
whatever the HashMap yields. Don't rely on those being sorted.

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
