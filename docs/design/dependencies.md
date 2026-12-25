# Dependencies: what is held back, and why

Status: current (December 2026)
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
  matching the `sqlx` version.
- `pnpm audit` and `cargo audit` for what is still flagged.
- pnpm enforces a minimum release age. If `pnpm add` offers to add a
  `minimumReleaseAgeExclude` entry to `pnpm-workspace.yaml`, pick an older
  release instead.
- After swapping a major version of `react`/`@types/react`, reinstall from
  scratch (`rm -rf node_modules */node_modules && pnpm install`). An
  incremental install left the hoisted `@types/react` link missing, and the
  type checker reported hundreds of bogus errors.

## Rust

**`crates/utils` and anything it shares with `crates/remote`.** `remote` is a
separate Cargo workspace that depends on `utils` by path, has its own
`Cargo.lock`, is built with `--locked` (`crates/remote/Dockerfile`), and pulls
an optional dependency from BloopAI's private `vibe-kanban-private` repo, so it
can't be resolved or built without that access. Any change to `utils`'s
dependency list makes `remote`'s lockfile stale. Held for now: in `utils`,
`dirs` 5, `shlex` 1, `similar` 2, `nix` 0.29, `windows-sys` 0.61, `winreg`
0.55; and everywhere, because `utils` shares them:

- `git2` 0.20: `libgit2-sys` may appear only once in a build, so `git2` can't
  move without `utils`. 0.20 has `unsound` warnings in `cargo audit`.
- `json-patch` 2: `utils::msg_store` and the services exchange `Patch` values.
- `jsonwebtoken` 10, `reqwest` 0.12: pinned the same way in `remote`. The codex
  crates use `reqwest` 0.12 too.

**Toolchain `nightly-2026-08-15`, `allocative` 0.3.4, and the codex crates.**
Nightly is only needed for the unstable `rustfmt.toml` options. From
`nightly-2026-09-01` on, `Infallible` is `!`, and `allocative` 0.3.4 no longer
compiles (two impls for the same type). `allocative` 0.3.7 fixes that but drops
what `starlark_map` 0.13 needs, and `starlark` comes in through
`codex-execpolicy`. So `cargo update` must be followed by `cargo update -p
allocative --precise 0.3.4`, and a newer toolchain needs a newer codex. The
codex crates (`codex-core`, `codex-protocol`, `codex-app-server-protocol`,
`mcp-types`) are pinned at `rust-v0.86.0`; upstream is past 0.180. Upgrading
them is an integration change (the JSON-RPC types VK speaks to the Codex CLI),
not a version bump. They also carry `rmcp` 0.12 and `lru` 0.16 with open
advisories.

**`sqlx` 0.9.** Needs Rust 1.94 (met). It would clear RUSTSEC-2026-0459
(bundled SQLite; only exploitable by a local attacker planting a crafted
database plus `-wal` file, which VK never opens). But `utils` derives `sqlx`
traits that `remote` uses, so it means upgrading `remote` too and
regenerating its Postgres offline cache (`pnpm run remote:prepare-db`, needs
Postgres).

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
share 0.5.33). Only the remote / organization features use them, which are
off unless the build sets `VK_SHARED_API_BASE`, and the code casts its
options through `unknown`, so the type checker can't catch API changes.
Upgrade together with someone who can run against a remote server.

**`@pierre/diffs` ~1.0.** 1.7 changed `FileDiffMetadata`. Only the deprecated
Workspaces UI (`ui-new`) uses it.

**`prettier` ~3.6.2.** 3.10 formats 36 files differently. Reformat in a
change of its own when few branches are open, then lift the pin.

**`@babel/core` 7.** `babel-plugin-react-compiler` is built on Babel 7.

**`@types/node` 22 in `e2e`.** Matches the Node version CI runs.

## Known issues the new tests surfaced

- `e2e/tests/phone.spec.ts`, "creating a task from the phone", fails about
  one run in four under full-suite load, on React 18 and 19 alike: after
  creating a task the phone UI sometimes stays on the board instead of
  opening it.
- `scripts/check-i18n.sh` reports missing translation keys in the non-English
  locales (`tasks` namespace: follow-up scheduling, phone board, turn
  collapse).
- Markdown tables gain a second separator row when the editor round-trips
  them (skipped test in `components/ui/wysiwyg/editor-config.test.ts`).
- The editor exports `_`, `*` and `\` escaped (`under\_score`), so prompts
  sent to agents carry backslashes. This was true before the lexical upgrade
  too.
