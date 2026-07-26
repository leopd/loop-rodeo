---
name: update-opencode-models
description: Update vibe-kanban's OpenCode model presets. Use when the user mentions updating OpenCode models, adding provider models (e.g. xai/Grok, anthropic, openai) or reasoning/thinking levels for the OpenCode executor.
---

# Update OpenCode Models

This skill documents how to add/adjust model presets for vibe-kanban's OpenCode
executor.

## How OpenCode Models Work in VK

The OpenCode CLI is **pinned** in `crates/executors/src/executors/opencode.rs`
in `build_command_builder()`:

```rust
let builder = CommandBuilder::new("npx -y opencode-ai@X.Y.Z")
```

VK runs OpenCode as a **server** (`serve`) and drives it over its local HTTP
API. Model selection is not a CLI flag; the `model` and `variant` values from the
profile are sent in the prompt request (see `sdk.rs`, `PromptRequest`).

Key fields on the `Opencode` executor struct (`opencode.rs`):

- `model: Option<String>` — **free-form**, format `provider/model-id`
  (e.g. `xai/grok-4.5`). Parsed by `parse_model` in `sdk.rs`, which splits on
  the first `/` into `{ providerID, modelID }`. There is **no** enumerated
  `#[schemars(description = ...)]` list to maintain (unlike Cursor Agent).
- `variant: Option<String>` — the **reasoning / thinking level** selector
  (e.g. `low`, `medium`, `high`). Sent as `variant` in the request.
- `agent: Option<String>` — OpenCode agent/mode (e.g. `plan`), aliased from
  `mode`.

Because the model field is free-form and passed straight to the OpenCode
server, VK does **not** gate models client-side. Any model your OpenCode
providers expose will work.

## Step 1: Determine the provider and model IDs

Models are provider-scoped. The source of truth is the Models.dev registry that
OpenCode uses:

```bash
curl -sL https://models.dev/api.json -o /tmp/modelsdev.json
python3 -c "
import json
d = json.load(open('/tmp/modelsdev.json'))
p = d['xai']          # provider key, e.g. 'xai', 'anthropic', 'openai'
for mid, info in p['models'].items():
    print(mid, '| reasoning:', info.get('reasoning'),
          '| effort:', [o.get('values') for o in info.get('reasoning_options', [])])
"
```

- The **model ID** is the registry key (e.g. `grok-4.5`); the VK `model` value
  is `<provider>/<model-id>` (e.g. `xai/grok-4.5`).
- The **variant / thinking levels** come from each model's `reasoning_options`
  (`type: "effort"`, `values: [...]`). Only create variants for values a model
  actually supports:
  - `grok-4.5` → `low`, `medium`, `high`
  - `grok-4.3` → `none`, `low`, `medium`, `high`
  - `grok-build-0.1` → `reasoning: true` but `reasoning_options: []` → **no**
    variant (omit `variant`).
- Skip non-coding models (image/video, e.g. `grok-imagine-*`).

If `curl`/network is unavailable, ask the user for the provider key and the
exact model IDs + supported effort levels. Do **not** invent model IDs.

## Step 2: Add presets in `default_profiles.json`

Under `executors.OPENCODE`, add profiles keyed in SCREAMING_SNAKE_CASE. Keep
`auto_approve: true` (matching the other OpenCode presets). Set `model` to
`provider/model-id` and `variant` to the effort level:

```json
"GROK_4_5_HIGH": {
  "OPENCODE": {
    "model": "xai/grok-4.5",
    "variant": "high",
    "auto_approve": true
  }
}
```

For a model with no effort options, omit `variant`:

```json
"GROK_BUILD_0_1": {
  "OPENCODE": {
    "model": "xai/grok-build-0.1",
    "auto_approve": true
  }
}
```

### UI labels and ordering

Profile keys render via `toPrettyCase()`, so `GROK_4_5_HIGH` → "Grok 4.5 High".
The JSON position does **not** control UI order (profiles deserialize into a
Rust `HashMap`). The frontend sorts these lists — see
**"Keep model/variant lists sorted in the UI"** below. Choosing effort suffixes
`LOW`/`MEDIUM`/`HIGH` etc. lets the shared comparator order them intuitively
(low → high) rather than alphabetically.

## Step 3: (Optional) Bump the pinned OpenCode CLI version

Only if you specifically need a newer OpenCode server's behavior. Edit
`build_command_builder()` in `opencode.rs` and re-test a run.

## Step 4: Verify

```bash
# Validate JSON
python3 -c "import json; json.load(open('crates/executors/default_profiles.json'))"

# Rust compiles (no type changes expected; model field is free-form)
cargo check -p executors

# Regenerate types/schemas (opencode.json schema has no model enum, so this
# usually produces no diff — run it anyway to be safe)
pnpm run generate-types

# Frontend
pnpm run check && pnpm run lint
```

## Keep model/variant lists sorted in the UI

When you add presets, they appear in selectors in the task chat box and
settings. Those lists **must** be sorted through the shared comparator so order
is deterministic (profiles come from a Rust HashMap):

- `frontend/src/utils/executor.ts` exports `compareProfileKeys`,
  `getExecutorOptions`, and `getVariantOptions`. All executor / variant / model
  preset lists rendered in the UI must sort with one of these.
- Never render `Object.keys(profiles)` / `Object.entries(profiles)` directly
  into a dropdown without sorting, and don't use a bare `.sort()` — that sorts
  the raw SCREAMING_SNAKE_CASE key and puts effort levels in the wrong order
  (High, Low, Medium). `compareProfileKeys` sorts DEFAULT-first, by the
  displayed label, with effort-aware ordering (low → high).

After adding presets, sanity-check that they appear sorted in the task-creation
chat box variant/model dropdown.

## Differences from the Cursor / Claude Code skills

| Aspect | Cursor Agent | Claude Code | OpenCode |
|--------|-------------|-------------|----------|
| Model source of truth | `cursor-agent --list-models` | Anthropic model IDs | Models.dev registry (`https://models.dev/api.json`) |
| Model field | Enumerated `#[schemars]` list | Free-form `model` | Free-form `model` (`provider/model-id`) |
| Thinking depth | Model variant (`-high`, `-max`) | `CLAUDE_CODE_EFFORT_LEVEL` env | `variant` field (from `reasoning_options`) |
| CLI role | binary must be installed to introspect | stability pin | stability pin (server mode) |

## Files Changed

1. `crates/executors/default_profiles.json` — Add/adjust `OPENCODE` presets
   (`model` = `provider/model-id`, optional `variant` = effort level).
2. `crates/executors/src/executors/opencode.rs` — Only if deliberately bumping
   the pinned OpenCode CLI version.
