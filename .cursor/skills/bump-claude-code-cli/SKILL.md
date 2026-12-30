---
name: bump-claude-code-cli
description: Bump LR's pinned Claude Code CLI version. Use when the user mentions bumping or upgrading the Claude Code CLI, when Claude Code aliases (opus, sonnet, haiku) run superseded models, or when new Anthropic models don't show up after Settings → Agents → Check for new models.
---

# Bump the pinned Claude Code CLI

## Model lists are not this skill's job

LR reads each agent's model list from the installed CLI when you click
**Settings → Agents → Check for new models** (`discover_models` on each executor;
see `docs/design/runtime-model-discovery.md`). Claude Code, Cursor Agent, OpenCode
and Codex are all covered, so a new model needs no code change and no LR release.
The presets in `crates/executors/default_profiles.json` are only the fallback for
installs where the CLI can't be probed. Don't hand-edit them to add a new model.

What discovery can't do is choose the Claude Code CLI version. That is a
deliberate stability decision, and it is what this skill covers.

## Why the pin matters: it decides which model an alias runs

Claude Code's discovery returns aliases, and the **CLI** resolves them, not the API.
A stale pin therefore runs stale models while the UI still just says "Opus".
Measured on one account on 2026-11-14, bumping 2.1.219 → 2.1.311:

| alias | resolves to on 2.1.219 | on 2.1.311 |
|---|---|---|
| `default` / `opus` | `claude-opus-5` | `claude-opus-5-5` |
| `sonnet` | `claude-sonnet-5` | `claude-sonnet-5-5` |
| `haiku` | `claude-haiku-4-5-20251001` | `claude-haiku-5-5` |

The fixture pair `CLAUDE_LIST_MODELS_2_1_219` / `_2_1_311` in
`crates/executors/src/model_discovery/fixtures.rs` preserves that diff.

Full model IDs are different: they go straight to the API, so an old CLI will run
a model released after it (CLI `2.1.32` runs `claude-opus-4-8`).

The `disabled` / `cc-update-required-*` flag is a **weaker** signal than it looks.
LR drops those entries and logs:

```
Claude Code reports 1 model(s) requiring a newer CLI than the pinned one: Fable 5.1 (disabled)
```

But the `Fable 5.1 (disabled)` entry asking for "2.1.255+" comes back identical on
2.1.219, 2.1.311 *and* 2.1.325, so it is not purely version-gated (entitlement is
the likely other factor) and its stated floor can be wrong. Investigate it; don't
bump on it alone, and don't expect the bump to clear it.

## Where the pin lives

`base_command()` in `crates/executors/src/executors/claude.rs`:

```rust
fn base_command(claude_code_router: bool) -> &'static str {
    if claude_code_router {
        "npx -y @musistudio/claude-code-router@X.Y.Z code"
    } else {
        "npx -y @anthropic-ai/claude-code@X.Y.Z"
    }
}
```

> Do **not** assume newer CLI versions are drop-in compatible. Anthropic does
> not follow strict semver here; e.g. `2.1.32` and `2.1.175` differ in
> behavior. Bump deliberately and re-test, rather than chasing "latest".

## Step 1: Pick the version

```bash
npm view @anthropic-ai/claude-code dist-tags --json   # stable lags latest; prefer stable
```

Pin the **`stable`** tag's version, not `latest`.

## Step 2: Capture the catalogue before the bump

```bash
cargo test -p executors --lib claude::tests::live -- --ignored --nocapture
```

This prints what the current pin offers and also checks that the control-channel
response shape hasn't moved. The raw probe command, for a version other than the
pin, is in `docs/design/runtime-model-discovery.md`.

## Step 3: Bump and diff

Edit `base_command()`, re-run the live test on the same account, and then:

1. **Record the new capture as a fixture** beside the old one
   (`CLAUDE_LIST_MODELS_<ver>` in `fixtures.rs`), with a doc comment listing what
   moved. This diff is the only way to see an alias quietly change targets.
2. **Note any entry that disappeared.** 2.1.311 dropped `opus[1m]`, so the
   `OPUS_1_M_*` variants vanished from discovery; anyone with one saved falls back.

## Step 4: Smoke-test LR's actual flag set

Not just `-p --model`: a flag removed between versions makes every task fail at
startup.

```bash
printf '%s\n' '{"type":"user","message":{"role":"user","content":[{"type":"text","text":"Reply with exactly: OK"}]}}' \
  | npx -y @anthropic-ai/claude-code@<NEW> -p --permission-prompt-tool=stdio \
      --dangerously-skip-permissions --model sonnet --verbose \
      --output-format=stream-json --input-format=stream-json \
      --include-partial-messages --replay-user-messages --no-session-persistence
```

Expect a `system/init` naming the resolved model, then `assistant` and
`result/success`. An auth error here still proves the flags parse.

## Step 5: Verify

```bash
cargo check -p executors
cargo test -p executors --lib claude::tests
```

## Step 6: Re-record the session fixtures (required)

A bump is not finished until the real-session fixtures come from the new
version. Run both Claude recorders with the CLI logged
in (`npx -y @anthropic-ai/claude-code@<NEW> /login` first if needed):

```bash
LR_RECORD=1 cargo test -p executors --lib recording::claude -- --ignored --nocapture --test-threads=1
cargo test -p executors --lib recording::dump_fixtures -- --ignored --nocapture
cargo test -p executors --lib claude::recorded_sessions
```

`crates/executors/src/executors/claude/fixtures/RECORDED_WITH` must now read
`@anthropic-ai/claude-code@<NEW>`. Review the fixture diff and fix any replay
test failure in the normalizer rather than by rewriting expectations. If you
can't record (not logged in, out of quota), stop and tell the user; don't land
the bump without fixtures. The full procedure is "Fixtures must match the pin"
in `docs/design/testing.md`.

## Optional: refresh the static fallback presets

If the fallback `CLAUDE_CODE` presets in `default_profiles.json` name superseded
models, update them while you're here. Use **full model IDs** (e.g.
`claude-opus-5-5`), not aliases, and set effort through the profile `env`:

```json
"OPUS_5_5_HIGH": {
  "CLAUDE_CODE": {
    "model": "claude-opus-5-5",
    "dangerously_skip_permissions": true,
    "env": { "CLAUDE_CODE_EFFORT_LEVEL": "high" }
  }
}
```

`CLAUDE_CODE_EFFORT_LEVEL` accepts `low`, `medium`, `high`, `xhigh`, `max`, and
works on CLI versions that lack the `--effort` flag.
