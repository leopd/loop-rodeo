---
name: update-claude-code-models
description: Update vibe-kanban's pinned Claude Code CLI version and its static fallback model presets. Use when the user mentions updating Claude Code models, adding new Anthropic models, bumping the pinned CLI, or when new Claude model versions are released.
---

# Update Claude Code Models

This skill documents how to update vibe-kanban's Claude Code executor to support new models.

## Read this first: models are discovered at runtime

**You usually do not need to add a model preset by hand.** At startup VK asks the
pinned CLI for its selectable catalogue via a `list_models` control request
(`ClaudeCode::discover_models` in `crates/executors/src/executors/claude.rs`) and
synthesizes profile variants from the answer. This works for OAuth subscribers and API
key users alike, so a newly released model appears on the next VK launch with no code
change. See `docs/design/runtime-model-discovery.md`.

What that leaves for this skill:

1. **The pinned CLI version** — still a manual stability decision, and now the main
   thing gating model availability (see below). This is the common reason to run this
   skill.
2. **The static fallback presets** in `default_profiles.json` — used only when the CLI
   cannot be probed at all (not installed, or an override points at a CLI too old to
   know `list_models`). Worth refreshing occasionally, but it is no longer what most
   users see.

### The pin is now the model gate

The note below about there being "no client-side model allow-list" is still true of
`--model` resolution, but discovery adds a wrinkle: the catalogue reflects what the
*pinned* CLI will let you select. Models that exist server-side but need a newer CLI
come back flagged `disabled` with a `cc-update-required-*` id. VK drops them and logs:

```
Claude Code reports 1 model(s) requiring a newer CLI than the pinned one: Fable 5.1 (disabled)
```

That log line is the signal to bump the pin. To see the current catalogue directly:

```bash
cargo test -p executors --lib claude::tests::live -- --ignored --nocapture
```

Run it before and after a pin bump — it is also the regression check that the
control-channel response shape hasn't moved.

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

VK invokes this CLI in headless mode (`-p`) and passes the model via `--model`.

### Pin a known-good CLI version; pass full model IDs

The pinned CLI version is a **stability** choice, not a model-availability gate.
The CLI passes the `--model` string straight through to the Anthropic API and
the API resolves it. There is **no client-side model allow-list**: an older CLI
will happily run a model released after it (verified: CLI `2.1.32` runs
`claude-opus-4-8` and `claude-sonnet-4-6`).

Because of this, **prefer pinning full model IDs** (e.g. `claude-opus-4-8`) in
the profiles rather than aliases like `"opus"`/`"sonnet"`. Aliases resolve to
whatever the **pinned CLI** considers latest, so on an older pin an alias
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

Do this when you need a newer CLI's behaviour, or when the discovery log reports
`cc-update-required-*` models you want to make selectable:

```bash
npm view @anthropic-ai/claude-code version
```

Edit `base_command()` in `crates/executors/src/executors/claude.rs`, then
**manually re-test** a headless run for each model before trusting it.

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
| Primary update action | Run `cursor-agent --list-models`, update `#[schemars]` description and profiles | Usually none — bump the pin if the catalogue reports gated models |
| Runtime discovery | `cursor-agent --list-models` (needs auth) | `list_models` control request (any credentials) |
| Model resolution | Exact IDs from `--list-models` | Aliases and full IDs from the catalogue, passed straight to the API |
| CLI version role | n/a | Stability pin, and the gate on which models the catalogue offers. Bump deliberately, not to "latest" |
| Thinking depth | Model variant (`-high`, `-max`) | `CLAUDE_CODE_EFFORT_LEVEL` env in profile |

## Files Changed

1. `crates/executors/src/executors/claude.rs` — `base_command()`, when deliberately bumping the pinned CLI version. Usually the only change needed.
2. `crates/executors/default_profiles.json` — the static fallback `CLAUDE_CODE` profiles (full model IDs + effort env). Only reached when the CLI can't be probed.
