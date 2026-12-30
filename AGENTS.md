# Repository Guidelines

## ⚠️ UI direction: classic UI only, Workspaces beta is DOA

This build ships two UIs. **We work on the classic UI. The new "Workspaces" UI is
deprecated-on-arrival (DOA) and we are not investing in it.**

- **Classic UI (the one we maintain)** — projects + Kanban board. Routes under
  `/local-projects/...` and `/settings/...` (the "LEGACY DESIGN ROUTES" block in
  `frontend/src/App.tsx`), pages in `frontend/src/pages` (e.g. `ProjectTasks.tsx`),
  components in `frontend/src/components/{layout,panels,dialogs,tasks,...}`.
  All new features, fixes, and tests go here.
- **Workspaces / new UI (DOA — ignore)** — everything under
  `frontend/src/components/ui-new/**` and `frontend/src/pages/ui-new/**`, plus the
  "NEW DESIGN ROUTES" block in `frontend/src/App.tsx` (`/workspaces/...` and
  `/projects/...`), gated by the `beta_workspaces` config flag
  (`crates/services/src/services/config/versions/v8.rs`). It is off by default and
  stays off. Nothing invites users into it — the "try the new UI" nav entries are
  commented out and the beta invitation dialog is no longer shown; the Settings
  toggle is the only way in. Don't add new entry points.

Rules of thumb for agents working in this repo:

- Do **not** add features to `ui-new`/`/workspaces`, and do not port classic-UI
  changes into it. Leaving the two UIs out of sync is expected and fine.
- Do **not** delete the `ui-new` code either — removing it is churn we don't want
  right now. It stays compiling and dormant.
- If a change to shared code (hooks, contexts, API clients, `shared/types.ts`)
  breaks `ui-new`, do the minimum needed to keep the build/typecheck green; don't
  redesign anything there.
- Naming is inconsistent for historical reasons: the directory is `ui-new`, the
  config flag is `beta_workspaces`, and i18n keys say `newUi`/`oldUi`/`tryNewUI`.
  They all refer to the same DOA UI.

## ⚠️ `crates/remote` is deprecated and unmaintained

`crates/remote` is the server for BloopAI's hosted, multi-user service
(accounts, organizations, shared issues, GitHub App, billing, ElectricSQL sync),
backed by Postgres. **It is deprecated and unmaintained in this fork.** We don't
deploy it, and the local app only talks to it when `LR_SHARED_API_BASE` is set,
which our builds never do. It isn't part of the root Cargo workspace (it has its
own `Cargo.lock`), and with the `vk-billing` feature it needs BloopAI's private
`vibe-kanban-private` repo.

- Do **not** add features to `crates/remote`, fix its bugs, or write tests for
  it. Leave `remote-frontend/`, which it serves, alone too.
- Do **not** delete it either; same reasoning as `ui-new`.
- It depends on `crates/utils` by path, so changes to `utils` can break its
  build or make its lockfile stale. That is accepted: Cargo can't load its
  manifest without the private repo, so it can't be checked here anyway.
  Don't hold `utils` or its dependencies back for it
  (`docs/design/dependencies.md`).
- The client side of it in the local app is dormant for the same reason:
  organizations, remote (shared) projects and signing in to BloopAI's service.
  That is `RemoteClient` (`crates/services/src/services/remote_client.rs`),
  `frontend/src/lib/remoteApi.ts`, `frontend/src/contexts/remote/`,
  `frontend/src/lib/electric/` (TanStack DB), `frontend/src/components/dialogs/org/`,
  the Settings → Organizations page and the sign-in dialog (`OAuthDialog`).
  Some of it is still visible in the classic UI but does nothing without
  `LR_SHARED_API_BASE`. Don't build new features on it.

## ⚠️ `crates/review` is deprecated and unmaintained

`crates/review` is the standalone `review` CLI (`npx vibe-kanban review <PR
URL>`). It clones a GitHub PR, uploads it to BloopAI's hosted service at
`api.vibekanban.com` and prints the AI-written summary that service returns.
**It is deprecated and unmaintained in this fork**: all of its real work
happens on a service we don't run, and nothing in the app depends on it. It is
unrelated to the in-app code review (`crates/server/src/routes/sessions/review.rs`,
the executors' review actions), which is maintained.

- Do **not** add features to it, fix its bugs, or write tests for it.
- Do **not** delete it either; same reasoning as `ui-new`. It stays in the
  workspace and compiling, and the pre-release workflow still ships the binary.
- It is left out of the Rust coverage report (`scripts/coverage.sh`).

## Project Structure & Module Organization
- `crates/`: Rust workspace crates — `server` (API + bins), `db` (SQLx models/migrations), `executors`, `services`, `utils`, `deployment`, `local-deployment`, `remote` and `review` (both deprecated and unmaintained, see above).
- `frontend/`: React + TypeScript app (Vite, Tailwind). Source in `frontend/src`.
- `frontend/src/components/dialogs`: Dialog components for the frontend.
- `frontend/src/components/ui-new/`, `frontend/src/pages/ui-new/`: DOA Workspaces beta UI — dormant, do not extend (see above).
- `remote-frontend/`: Remote deployment frontend, served by `crates/remote` (deprecated and unmaintained, see above).
- `shared/`: Generated TypeScript types (`shared/types.ts`). Do not edit directly.
- `assets/`, `dev_assets_seed/`, `dev_assets/`: Packaged and local dev assets.
- `npx-cli/`: Files published to the npm CLI package.
- `scripts/`: Dev helpers (ports, DB preparation).
- `docs/`: Documentation files.
- `docs/design/`: Design notes (plain Markdown, not part of the Mintlify site). Read
  `docs/design/agent-run-lifecycle.md` before changing how an executor decides a run
  is over, the hung-agent stop, or background-process tracking: it records how Claude Code
  and Cursor actually behave, measured, and how to re-measure them.
  Read `docs/design/agent-prompts.md` before changing the agent instruction
  layers (LR system / project / agent prompts) or how an executor receives them.
  Read `docs/design/mcp-registration.md` before changing how agents are given
  the `vibe_kanban` MCP server (per-launch `--mcp-config` vs config-file entries).
  Read `docs/design/testing.md` before adding a test layer or touching the
  API/browser test harnesses: it describes the sandbox (`LR_ASSET_DIR`,
  `LR_TEMP_DIR`, `LR_CACHE_DIR`), why agents there are always the QA mock, and
  why none of it may connect to the live server.
  It also says how to re-record the real agent sessions the executor
  normalizer tests replay. **Bumping any agent's pinned CLI version must
  re-record that agent's fixtures in the same change** (`fixtures/RECORDED_WITH`
  must name the new version); if you can't record, stop and say so rather
  than landing the bump without them.
  Read `docs/design/codex-app-server.md` before changing the Codex executor
  or bumping its pinned CLI: LR speaks the app-server protocol through its own
  types, and the note says what was measured and how to test against real Codex.
  Read `docs/design/dependencies.md` before upgrading dependencies or the
  Rust toolchain: several are held back on purpose (the `remote` crate's
  lockfile, codex), and it says why. It also explains how the frontend's
  Tailwind 4 stylesheets are put together; read it before changing them.
  Read `docs/design/phone-layout.md` before changing how the classic UI lays
  out on phones (`useIsPhone`, the `touch:` variant, viewport height and the
  on-screen keyboard); it also lists what still needs checking on a real device.
  Read `docs/design/mcp-auth.md` before changing how the `vibe_kanban` MCP server
  identifies its caller, or adding auth to the backend API.
  Read `docs/design/looptags.md` before changing looptags (hooks, looptag
  agents, the looptag tools, definitions); it says what is built and what
  was decided while building it. `docs/design/mcp-auth.md` says how the
  looptag tools tell which agent is calling.
  Read `docs/design/file-viewer.md` before changing how worktree files are
  served to the browser (`/task-attempts/{id}/files/...`): it explains the
  sandbox that keeps agent-written pages away from the API.
- `.cursor/skills/`: Skill definitions (SKILL.md files) used by both Cursor and Claude Code agents. Check here for documented procedures on recurring tasks like bumping the pinned Claude Code CLI.

## Managing Shared Types Between Rust and TypeScript

ts-rs allows you to derive TypeScript types from Rust structs/enums. By annotating your Rust types with #[derive(TS)] and related macros, ts-rs will generate .ts declaration files for those types.
When making changes to the types, you can regenerate them using `pnpm run generate-types`
Do not manually edit shared/types.ts, instead edit crates/server/src/bin/generate_types.rs

## Build, Test, and Development Commands
- Install: `pnpm i`
- Run dev (frontend + backend with ports auto-assigned): `pnpm run dev`
- Backend (watch): `pnpm run backend:dev:watch`
- Frontend (dev): `pnpm run frontend:dev`
- Type checks: `pnpm run check` (frontend) and `pnpm run backend:check` (Rust cargo check)
- Rust tests: `cargo test --workspace`
- Generate TS types from Rust: `pnpm run generate-types` (or `generate-types:check` in CI)
- Prepare SQLx (offline): `pnpm run prepare-db`
- Prepare SQLx (remote package, postgres): `pnpm run remote:prepare-db`
- Local NPX build: `pnpm run build:npx` then `pnpm pack` in `npx-cli/`

## Coding Style & Naming Conventions
- Rust: `rustfmt` enforced (`rustfmt.toml`, run with the pinned nightly via `pnpm run format`; builds use stable); group imports by crate; snake_case modules, PascalCase types.
- TypeScript/React: ESLint + Prettier (2 spaces, single quotes, 80 cols). PascalCase components, camelCase vars/functions, kebab-case file names where practical.
- Keep functions small, add `Debug`/`Serialize`/`Deserialize` where useful.

## Testing Guidelines
- Everything except the browser: `pnpm run test` (Vitest, `cargo test --workspace`,
  and the API tests that run the mock agent).
- Browser tests (Playwright, `e2e/`): `pnpm run test:e2e`. Builds the frontend and
  a `qa-mode` server first; run them when touching the conversation view, layout,
  the phone UI, or the agent-run lifecycle.
- API tests: `crates/server/tests/api/` start the real server per test in a
  sandbox. Add HTTP-level behaviour there; agent runs go in `attempts.rs`
  (`qa-mode` only, `pnpm run backend:test:agents`).
- Coverage, reported but not enforced: `pnpm run coverage`.
- In-memory SQLite for Rust tests: `db::test_support::{empty_pool, migrated_pool}`
  (enable the db crate's `test-support` feature in `[dev-dependencies]`).
- Rust: prefer unit tests alongside code (`#[cfg(test)]`), run `cargo test --workspace`. Add tests for new logic and edge cases.
- **All new frontend code should have unit tests.** Add them in the same commit as
  the code, next to it. The existing suite is thin, so treat every new or touched
  module as an opportunity to close the gap — but don't retrofit tests for
  unrelated code you happen to be reading.
- Frontend: ensure `pnpm run check` and `pnpm run lint` pass.
- Prefer extracting pure logic (option building, filtering, formatting) into a
  `utils/` module and testing that directly; it's cheaper and more durable than
  driving the same logic through a rendered component.

### Frontend tests (Vitest)
- Run once: `pnpm run frontend:test` from the repo root, or `pnpm run test` from `frontend/`.
- Watch mode while developing: `cd frontend && pnpm run test:watch`.
- A single file: `cd frontend && npx vitest run src/lib/MessageList.test.tsx`.
- Runner config lives in `frontend/vitest.config.ts` — deliberately separate from
  `vite.config.ts`, which pulls in the React compiler babel pass that tests don't
  need. Environment is `jsdom`; `@/` and `shared/` aliases work.
- Place tests next to the code as `<Thing>.test.ts(x)`; `frontend/vitest.config.ts`
  picks up `src/**/*.test.{ts,tsx}`. Import `describe`/`it`/`expect`/`vi` from
  `vitest` explicitly (globals are not enabled).
- Render with `@testing-library/react`. Note that jsdom reports every element as
  zero-height, so components that virtualize on measured size (anything built on
  `react-virtuoso`) render no rows — stub the list and assert on the props it
  receives instead. `src/lib/MessageList.test.tsx` is the worked example, and
  `src/components/tasks/VariantSelector.test.tsx` applies the same trick to a
  Virtuoso-backed dropdown.
- Stubbing the layer below is not enough on its own: a suite where every layer
  is tested against a stub of the next never runs two of them together, and
  never runs two *instances* (two attempts, two conversations) against state
  they share. For anything with a lifecycle — streams, global stores, effects
  that outlive their component — add one test that wires the real pieces
  together and stands in only for the network.
  `src/components/logs/VirtualizedList.integration.test.tsx` is the worked
  example: the real history hook, list, store and `react-virtuoso`, made to
  render rows in jsdom with `VirtuosoMockContext` plus a scroller that reports
  a height. It checks *what* is rendered, not *where* — scroll position still
  has no test coverage and needs a real browser.
- Because globals are off, Testing Library's automatic cleanup never registers:
  add `afterEach(cleanup)` in any file that renders more than once, or leaked DOM
  from an earlier test will break `getByRole` with "found multiple elements".
- `@testing-library/jest-dom` is **not** installed, so matchers like
  `toBeDisabled` / `toBeEmptyDOMElement` don't exist. Assert on the DOM directly
  (`el.disabled`, `el.textContent`, `container.innerHTML`).
- ESLint's `check-file` rule uses `ignoreMiddleExtensions`, so `.test.` is
  invisible to it: a `Thing.test.tsx` is named as if it were `Thing.tsx` and must
  be **PascalCase**. Hook and util tests should therefore be `.ts`, not `.tsx`
  (use `createElement` if you need a provider wrapper) so they can keep the
  camelCase name of the module they cover.
- Check that a test can actually fail. After writing one, break the code it
  covers and confirm it goes red — async assertions are especially prone to
  passing vacuously (e.g. a "does not retry" test whose wait window is shorter
  than react-query's 1s retry backoff; set `retryDelay: 0` on the test's
  `QueryClient` so a retry would be observable immediately).
- Shared helpers live in `src/test/`: `renderWithProviders` / `makeQueryClient`
  (`render.ts`), `makeTask` (`fixtures.ts`), `makeProject` / `makeRepo` /
  `makeConfig` (`settingsFixtures.ts`), and `SelectStub.tsx` for the Radix select
  (`vi.mock('@/components/ui/select', () => import('@/test/SelectStub'))`).
- A known bug you aren't fixing goes in as `it.skip` (Rust: `#[ignore]`) with a
  comment saying what is wrong, so the fix comes with its test.
- CI (`.github/workflows/test.yml`) runs on every PR and push to main; see
  `docs/design/testing.md`.

## Security & Config Tips
- Use `.env` for local overrides; never commit secrets. Key envs: `FRONTEND_PORT`, `BACKEND_PORT`, `HOST` 
- Dev ports and assets are managed by `scripts/setup-dev-environment.js`.
