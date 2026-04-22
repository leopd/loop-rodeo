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

## Step 5: Verify Changes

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
| Composer | `composer-2-fast` | Internal Cursor model |

Effort levels: `low`, `medium`, `high`, `xhigh`, `max`

## Files Changed

1. `crates/executors/src/executors/cursor.rs` - Schema description
2. `crates/executors/default_profiles.json` - Preset configurations  
3. `shared/schemas/cursor_agent.json` - Regenerated automatically
