# Dependencies: what is held back, and why

Status: current (December 2026; `crates/remote` holds lifted)
Scope: `Cargo.toml` / `Cargo.lock`, `rust-toolchain.toml`, the pnpm workspace
(`frontend`, `remote-frontend`, `e2e`) and `pnpm-lock.yaml`

Everything was brought up to date in December 2026, each major upgrade checked
against the full suite (Vitest, Rust unit and API tests, Playwright). The
packages below were left behind on purpose. Read this before "just bumping"
one of them.

## How to check an upgrade

- Frontend: `pnpm run check`, `pnpm run lint`, `cd frontend && pnpm run
  format:check`, `pnpm run frontend:test`, `pnpm run test:e2e`.
- Rust: what the `test` job in `.github/workflows/test.yml` runs (fmt, both
  clippy runs, `generate-types:check`, `prepare-db:check`, `cargo test
  --workspace`, `pnpm run backend:test:agents`). `prepare-db:check` needs
  `sqlx-cli` (`cargo install sqlx-cli --no-default-features --features sqlite`)
  matching the `sqlx` version. After upgrading `sqlx`, regenerate `.sqlx`
  (`pnpm run prepare-db`) and compare each query's `nullable` list with the
  old one: in 0.9 a `RETURNING` column that is nullable in the schema was
  inferred non-null and NULL then failed to decode. Columns that can be NULL
  are marked `"name?: Type"` rather than left to inference.
- `git2` 0.22 (libgit2 2.0) makes status and workdir diffs refresh the
  index, taking `index.lock`. VK reads worktrees agents are committing in,
  so anything new that reads status or a workdir diff through `git2` should
  set `update_index(false)`, as `check_worktree_clean` does.
- `pnpm audit` and `cargo audit` for what is still flagged.
- pnpm enforces a minimum release age. If `pnpm add` offers to add a
  `minimumReleaseAgeExclude` entry to `pnpm-workspace.yaml`, pick an older
  release instead.
- After swapping a major version of `react`/`@types/react`, reinstall from
  scratch (`rm -rf node_modules */node_modules && pnpm install`). An
  incremental install left the hoisted `@types/react` link missing, and the
  type checker reported hundreds of bogus errors.

## Rust

**`crates/remote` is not kept building.** It is deprecated and unused (see
`AGENTS.md`), depends on `crates/utils` by path, has its own `Cargo.lock`, and
Cargo can't even load its manifest without BloopAI's private
`vibe-kanban-private` repo. So `utils`'s dependencies move with the rest of
the workspace, and `remote`'s lockfile (and possibly its build) is left stale.
That is deliberate; don't hold `utils` back for it.

**Toolchain: stable 1.101.0 for builds, a pinned nightly for rustfmt only.**
`rust-toolchain.toml` pins stable. Nothing in the workspace uses unstable
language features; the only nightly-only thing is two `rustfmt.toml` options
(`group_imports`, `imports_granularity`). Stable rustfmt ignores them with a
warning and would stop enforcing the import layout, so formatting goes through
`nightly-2026-12-23` (`pnpm run format`, and the fmt check in
`.github/workflows/test.yml`; the date appears in both, keep them in step).
Install it with `rustup toolchain install nightly-2026-12-23 --profile minimal
--component rustfmt`. Moving the rustfmt nightly is safe whenever
`cargo +nightly-<date> fmt --all --check` is clean.

Until December 2026 the whole build was pinned to `nightly-2026-08-15`, inherited
from upstream (BloopAI moved 1.89.0 → nightly in December 2025 for the same
rustfmt options) and then held because nightlies from `nightly-2026-09-01` on
make `Infallible` be `!`, which breaks `allocative` 0.3.4 (two impls for the
same type). That change is nightly-only so far: stable 1.99.0 and 1.101.0 both
pass `cargo check`/`clippy -D warnings`/`cargo test` on the workspace (the only
noise is a future-incompat warning for `starlark` 0.13). Before bumping stable,
run the checks above; if a stable release ships the `!` change, `allocative`
0.3.4 breaks and the fix is a newer codex (below), not going back to nightly.
`allocative` 0.3.7 fixes that but drops what `starlark_map` 0.13 needs, and
`starlark` comes in through `codex-execpolicy`. So `cargo update` must be followed by `cargo update -p
allocative --precise 0.3.4`, and a toolchain with the `!` change needs a
newer codex. The
codex crates (`codex-core`, `codex-protocol`, `codex-app-server-protocol`,
`mcp-types`) are pinned at `rust-v0.86.0`; upstream is past 0.180. Upgrading
them is an integration change (the JSON-RPC types VK speaks to the Codex CLI),
not a version bump, and needs a logged-in Codex CLI to test (VK runs
`npx -y @openai/codex@<version>`, pinned to the crates' version in
`crates/executors/src/executors/codex.rs`). They also carry `rmcp` 0.12 (the
only open `cargo audit` advisories), `lru` 0.16 and `reqwest` 0.12.

**`agent-client-protocol` 0.8.** Upstream is at 5.x. Like codex, it is the
protocol for ACP agents, so upgrading it is an integration change.

## Frontend

**Tailwind 3** (with `tailwind-merge` 2, `tailwind-scrollbar` 3). Tailwind 4 is
a migration, not a bump: the classic UI is scoped with `important:
'.legacy-design'` (v4 has no selector form), the app builds two Tailwind
configs side by side (`tailwind.legacy.config.js`, `tailwind.new.config.js`),
v4 needs Safari 16.4+ / Chrome 111+ / Firefox 128+, and the official
`@tailwindcss/upgrade` tool rewrote 121 files (`outline-none` →
`outline-hidden`, ring/shadow/rounded scale shifts) before crashing on
`tailwind-scrollbar` 3. The e2e suite checks behaviour, not looks, so it can't
confirm the result.

**TypeScript 6.0, not 7.** TypeScript 7 is the native (Go) compiler;
typescript-eslint supports TypeScript below 6.1 only.

**`@tanstack/react-db` 0.1.77 and `@tanstack/electric-db-collection` 0.2.41,
exact.** Each pins an exact `@tanstack/db`, and they must agree (these two
share 0.5.33). Only the organization / remote-project features use them,
which are dormant (they need `crates/remote`), and the code casts its options
through `unknown`, so nothing here can check an upgrade. Leave them.

**`@pierre/diffs` ~1.0.** 1.7 changed `FileDiffMetadata`. Only the deprecated
Workspaces UI (`ui-new`) uses it.

**`@babel/core` 7.** `babel-plugin-react-compiler` is built on Babel 7.

**`@types/node` 22 in `e2e`.** Matches the Node version CI runs.

## Known issues the new tests surfaced

- `scripts/check-i18n.sh` reports missing translation keys in the non-English
  locales (`tasks` namespace: follow-up scheduling, phone board, turn
  collapse).
- Markdown tables gain a second separator row when the editor round-trips
  them (skipped test in `components/ui/wysiwyg/editor-config.test.ts`).
- The editor exports `_`, `*` and `\` escaped (`under\_score`), so prompts
  sent to agents carry backslashes. This was true before the lexical upgrade
  too.
