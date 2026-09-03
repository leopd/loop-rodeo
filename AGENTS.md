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

## Project Structure & Module Organization
- `crates/`: Rust workspace crates — `server` (API + bins), `db` (SQLx models/migrations), `executors`, `services`, `utils`, `deployment`, `local-deployment`, `remote`.
- `frontend/`: React + TypeScript app (Vite, Tailwind). Source in `frontend/src`.
- `frontend/src/components/dialogs`: Dialog components for the frontend.
- `frontend/src/components/ui-new/`, `frontend/src/pages/ui-new/`: DOA Workspaces beta UI — dormant, do not extend (see above).
- `remote-frontend/`: Remote deployment frontend.
- `shared/`: Generated TypeScript types (`shared/types.ts`). Do not edit directly.
- `assets/`, `dev_assets_seed/`, `dev_assets/`: Packaged and local dev assets.
- `npx-cli/`: Files published to the npm CLI package.
- `scripts/`: Dev helpers (ports, DB preparation).
- `docs/`: Documentation files.
- `.cursor/skills/`: Skill definitions (SKILL.md files) used by both Cursor and Claude Code agents. Check here for documented procedures on recurring tasks like updating model lists.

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
- Rust: `rustfmt` enforced (`rustfmt.toml`); group imports by crate; snake_case modules, PascalCase types.
- TypeScript/React: ESLint + Prettier (2 spaces, single quotes, 80 cols). PascalCase components, camelCase vars/functions, kebab-case file names where practical.
- Keep functions small, add `Debug`/`Serialize`/`Deserialize` where useful.

## Testing Guidelines
- Everything: `pnpm run test` (frontend Vitest suite + `cargo test --workspace`).
- Rust: prefer unit tests alongside code (`#[cfg(test)]`), run `cargo test --workspace`. Add tests for new logic and edge cases.
- Frontend: ensure `pnpm run check` and `pnpm run lint` pass. If adding runtime logic, include lightweight tests in the same directory.

### Frontend tests (Vitest)
- Run once: `pnpm run frontend:test` from the repo root, or `pnpm run test` from `frontend/`.
- Watch mode while developing: `cd frontend && pnpm run test:watch`.
- A single file: `cd frontend && npx vitest run src/lib/MessageList.test.tsx`.
- Runner config lives in `frontend/vitest.config.ts` — deliberately separate from
  `vite.config.ts`, which pulls in the Sentry plugin and the React compiler babel
  pass that tests don't need. Environment is `jsdom`; `@/` and `shared/` aliases work.
- Place tests next to the code as `<Thing>.test.ts(x)`; `frontend/vitest.config.ts`
  picks up `src/**/*.test.{ts,tsx}`. Import `describe`/`it`/`expect`/`vi` from
  `vitest` explicitly (globals are not enabled).
- Render with `@testing-library/react`. Note that jsdom reports every element as
  zero-height, so components that virtualize on measured size (anything built on
  `react-virtuoso`) render no rows — stub the list and assert on the props it
  receives instead. `src/lib/MessageList.test.tsx` is the worked example.
- CI runs the suite in the `Test frontend` step of `.github/workflows/test.yml`.

## Security & Config Tips
- Use `.env` for local overrides; never commit secrets. Key envs: `FRONTEND_PORT`, `BACKEND_PORT`, `HOST` 
- Dev ports and assets are managed by `scripts/setup-dev-environment.js`.
