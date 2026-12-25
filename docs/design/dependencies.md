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

**`remote-frontend` stays on Tailwind 3.** It is deprecated with
`crates/remote` (see `AGENTS.md`). `frontend` moved to Tailwind 4 in December
2026; how, and what to watch for, is below.

### Tailwind 4 in `frontend`

Tailwind 4.3 with `@tailwindcss/vite` (no PostCSS config), `tailwind-merge` 3,
`tailwind-scrollbar` 4 (Workspaces only), `tw-animate-css` in place of
`tailwindcss-animate`; container queries are built in. There are no JS
configs any more: each design's theme lives in its stylesheet,
`src/styles/legacy/index.css` (classic) and `src/styles/new/index.css`
(Workspaces). The goal was no visible change to the classic UI. The header
comment of the legacy stylesheet says how it is built; in short:

- **Scoping.** Tailwind 3's `important: '.legacy-design'` has no Tailwind 4
  equivalent. The utilities are generated inside a `.legacy-design { }` rule
  (`@tailwind utilities` nested), which gives the same `.legacy-design .p-4`
  selectors and specificity.
- **No cascade layers.** Tailwind 4 normally emits `@layer theme, base,
  components, utilities`, and unlayered CSS beats layered CSS whatever the
  specificity, so the diff viewer overrides, `@git-diff-view`, xterm and
  CodeMirror would all have started winning over utilities. Both stylesheets
  are unlayered, like Tailwind 3's output. Don't wrap rules in `@layer`.
- **One preflight, two stylesheets.** Both stylesheets are always on the page
  (`App.tsx` imports both scopes). Theme values are `@theme inline` (including
  the default theme, `theme(inline)`), so neither can change the other through
  `:root` variables. Only the classic stylesheet imports preflight.
- **Tailwind 3 behaviour kept:** the v3 colour palette
  (`src/styles/legacy/v3-palette.css`; v4's oklch colours look different), v3
  sans/mono font stacks, ring width 3px and colour `--primary`, placeholder
  colour gray-400, pointer cursor on buttons, 1px table-cell padding, and
  `space-x/y-*` as margins on every child but the first. Tailwind 4 puts them on
  every child but the last with a zero-specificity selector, which does nothing
  under an inline `<label>` and loses to any later rule; see the comment above
  the `@utility space-y-*` overrides. The three `divide-*` uses were written
  out with Tailwind 3's selector instead.
- **Accepted Tailwind 4 behaviour:** `hover:` applies only on devices that can
  hover (no sticky hover after a tap; hover-only controls are shown on touch
  screens by the `touch:` variant). Tailwind 4 needs Safari 16.4+, Chrome 111+,
  Firefox 128+.
- **`cn()` merges classes.** `cn()` in `src/lib/utils.ts` runs
  `tailwind-merge`, so a later class wins over an earlier one that sets the
  same thing (`cn('flex-col', className)` lets a caller pass `flex-row`).
  Without it, the winner was whichever utility Tailwind happens to emit last,
  and Tailwind 4 emits them in a different order than 3 did. The migration
  kept four such conflicts as they rendered under v3. Turning the merge on
  (December 2026) made each caller's `className` win, as written:
  - the task form's pickers: agent and variant share a row on phones, with the
    branch below;
  - its description placeholder: the editor's `className`, then `truncate`;
  - `ImagePreviewDialog`'s footer: left-aligned.

  It also changed about forty other places where a component's base class had
  been beating the caller's `className`, for example dialogs that ask for
  `max-w-5xl` (View processes, Related tasks), `CardContent` with `p-0`, and
  board column headers (`bg-background` instead of `Card`'s `bg-card`). Its
  config teaches it the custom theme names (`text-cta`, `border-base`,
  `bg-diagonal-lines`, the custom spacing). It also stops it dropping `leading-*`
  before a `text-*`, since in our CSS `leading-*` wins either way. Add new
  custom theme names there too. Workspaces colour names (`text-low`, `bg-panel`)
  do nothing in the classic UI, but `cn()` still counts them as colours, so
  keep them out of classic components.
- **Fixed by the upgrade, so visible:** in the Tailwind 3 production build
  every non-inset `ring-*` drew nothing (the minifier emptied
  `--tw-ring-inset`, which made the whole `box-shadow` invalid; focus rings
  were unaffected because focused elements get `ring-inset`). These now
  render: the current search match in raw logs (`ring-1 ring-yellow-500`), the
  switch thumb's small shadow, and the keyboard-highlighted branch in the
  branch picker (`ring-2 ring-accent`; invisible in practice, since `--accent`
  is the background colour unless VS Code supplies `--vscode-focusBorder`).
- **The upgrade tool's template rewrite** is mostly optional canonicalising
  (`z-[10000]` → `z-10000`, `!x` → `x!`, `[&>*]:` → `*:`); only the renames v4
  needs were kept (`outline-none` → `outline-hidden`, `flex-shrink-0` →
  `shrink-0`, the shadow/blur scale shifts, `[--var]` → `(--var)`, stacked
  variant order). It also renamed non-class strings: a Button variant
  (`'outline'`), a `blur` event name and test names. Check its output by hand.

To check a styling change: `pnpm run test:visual [ref]` screenshots the classic
UI built from `ref` (default: where the branch left `main`) and from the
working tree against the same
sandboxed server, and writes a side-by-side report with pixel diffs; with
`VISUAL_STYLES=1` it also saves every element's computed style for both builds.
`e2e/tests/styles.spec.ts` checks the points above that are easy to undo.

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
