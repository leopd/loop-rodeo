---
name: update-claude-code-models
description: Update vibe-kanban's Claude Code CLI version and model presets. Use when the user mentions updating Claude Code models, adding new Anthropic models, or when new Claude model versions are released.
---

# Update Claude Code Models

This skill documents how to update vibe-kanban's Claude Code executor to support new models.

## How Claude Code Models Work in VK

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

The OPUS preset in `default_profiles.json` uses the `"opus"` alias, which
resolves to whatever model the **pinned CLI version** considers latest. This
means **the pinned CLI version determines which models are available and what
aliases resolve to**. If the CLI is old, `"opus"` resolves to an old model
even though newer models exist.

## Step 1: Check the Latest CLI Version

```bash
npm view @anthropic-ai/claude-code version
```

## Step 2: Bump the Pinned CLI Version

Edit `crates/executors/src/executors/claude.rs` and update the version in the
`base_command()` function. Change the `@anthropic-ai/claude-code@X.Y.Z` version
string to the latest version from Step 1.

This is the primary action needed — it updates what models the `opus`/`sonnet`
aliases resolve to and what full model names are accepted.

## Step 3: (Optional) Update Default Profiles

The presets in `crates/executors/default_profiles.json` under `CLAUDE_CODE`
usually don't need changes because they use aliases like `"opus"` that
auto-resolve. Only edit profiles if you want to:

- Add a new preset variant (e.g. pinning a specific model version)
- Remove a deprecated preset

Each preset uses this format:
```json
"PROFILE_NAME": {
  "CLAUDE_CODE": {
    "model": "model-alias-or-full-name"
  }
}
```

Profile names are SCREAMING_SNAKE_CASE (displayed via `toPrettyCase()` in UI).

## Step 4: Verify Changes

```bash
# Check Rust compiles
cargo check -p executors
```

## Differences from Cursor Agent Skill

| Aspect | Cursor Agent | Claude Code |
|--------|-------------|-------------|
| Primary update action | Run `cursor-agent --list-models`, update `#[schemars]` description and profiles | Bump pinned CLI version in `base_command()` |
| Model resolution | Exact IDs from `--list-models` | Aliases (`opus`, `sonnet`) resolved by CLI |
| Schema description | Enumerated list in `#[schemars]` | Free-form, no enumeration |
| Why models get stale | New model IDs not listed in schema/profiles | Pinned CLI version too old |

## Files Changed

1. `crates/executors/src/executors/claude.rs` - Pinned CLI version in `base_command()`
2. `crates/executors/default_profiles.json` - Only if adding/changing presets
