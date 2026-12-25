# Test plan: filling the gaps

Status: done (2026-12-25); the suite as built is described in `docs/design/testing.md`
Scope: the classic UI (`frontend/src`, excluding `ui-new`) and the Rust crates

## Where the suite stands (2026-12-24)

- **Frontend:** 73 Vitest files, about 900 cases. Mostly `utils/`, hooks and
  individual components. Two integration tests wire real pieces together
  (`VirtualizedList.integration.test.tsx`, `useDraftSaver.integration.test.ts`).
  Nothing under `frontend/src/pages` has a test.
- **Rust:** about 430 tests, mostly inline `#[cfg(test)]` modules. Integration
  tests exist only in `crates/git/tests` and `crates/services/tests`.
- **No end-to-end tests.** Scroll behaviour, layout, phone/keyboard handling, and
  the full path from creating a task to the agent finishing and the card moving
  have only ever been checked by hand.

These gaps were found by checking which files contain a test, not by measuring
coverage. A file without a `#[test]` of its own may still be exercised by an
integration test elsewhere (`crates/git/src/lib.rs` probably is, from
`crates/git/tests`). Phase 5 replaces this rough check with real coverage
numbers.

## Biggest untested areas

| Area | Size | Why it matters |
| --- | --- | --- |
| `server/src/routes/task_attempts.rs` + `task_attempts/pr.rs` | about 3,000 lines | The core workflow: start, follow-up, merge, PR. No tests at the HTTP layer. |
| `server/src/routes/config.rs`, `projects.rs`, `tasks.rs` | about 1,500 lines | Everything the UI calls. No tests at the HTTP layer. |
| `server/src/error.rs` | 524 lines | Maps errors to status codes. Pure logic, cheap to test. |
| `services/container.rs` | 1,542 lines | Attempt and process lifecycle. |
| `services/events/{streams,patches}.rs`, `diff_stream.rs` | about 1,450 lines | Live UI streams. Several past bugs came from here (pre-commit reads, ordering between snapshot and subscribe). |
| `db/models/execution_process.rs` | 776 lines | Process state queries. |
| `executors/{codex,droid,acp}/normalize_logs.rs` | about 3,300 lines | Log parsing. By contrast, `claude.rs` has 56 tests. |
| `executors/{codex,opencode}/slash_commands.rs` | about 1,150 lines | Parsing. |
| `frontend/src/pages/ProjectTasks.tsx` | 965 lines | The main page: routing between board, task and attempt, plus the phone layout. |
| `frontend/src/pages/settings/*` | about 3,600 lines | Settings forms: loading, tracking unsaved edits, saving. |

## Phase 0: Infrastructure (do first; everything else depends on it)

1. **Make the asset directory overridable.**
   - Problem: `utils::assets::asset_dir()` is hard-coded. Debug builds use
     `<repo>/dev_assets` and release builds use `~/.local/share/vibe-kanban`.
     Building a `LocalDeployment` in a test would therefore write config and the
     database into one of those directories.
   - Fix: add a `VK_ASSET_DIR` environment override, checked first. Tests and
     end-to-end runs point it at a temporary directory.
2. **One shared helper for an in-memory database.**
   - Problem: `test_pool()` (in-memory SQLite plus migrations) is copied in five
     places: db `task`, `project` and `workspace`; services `approvals`; server
     `containers`.
   - Fix: move it to `db::test_support`, behind a `test-support` feature that
     the other crates enable in `[dev-dependencies]`.
3. **A shared frontend render helper** in `frontend/src/test/`. It provides:
   - a `QueryClient` with `retry: false` and `retryDelay: 0`
   - a `MemoryRouter`
   - i18n
   - the config/user-system providers that pages need

## Phase 1: Rust tests of the HTTP routes (highest value)

Build the real router (`server::routes::router`) on top of a real
`LocalDeployment`, with these test inputs:

- `VK_ASSET_DIR` pointing at a temporary directory
- a temporary git repo created by the test

Drive it in-process with `tower::ServiceExt::oneshot`. No port and no browser
are needed. The tests go in `crates/server/tests/api/`.

Tests:

- **Projects / repos / tasks:** create, list, update, delete, reorder. Check the
  shapes of the JSON responses against `shared/types.ts`.
- **Task attempts:**
  - Create an attempt and check that it gets a worktree and branch.
  - Follow-up.
  - Stop.
  - Merge into the base branch, both clean and with a conflict.
  - Diff and branch status.
- **Agent runs with the mock executor:**
  - Start an attempt using the existing `QaMockExecutor` (it is built only with
    `--features qa-mode`).
  - Check that the run ends, the attempt finishes, and the task moves to In
    Review.
  - These run as a separate CI step: `cargo test -p server --features qa-mode
    --test api`. `cargo test --workspace` leaves the feature off.
- **Error mapping:** unit tests for `error.rs` (each error maps to a status code
  and message).
- **Websocket streams:** subscribe to the tasks/events stream, change a row, and
  check that the patch arrives with the committed value. This guards against the
  pre-commit-read bug class (see `vk-sqlite-hook-precommit-read`). Use a
  file-backed database in a temporary directory, not `:memory:`, because that
  bug never reproduced on tmpfs or in memory.

## Phase 2: Rust logic gaps

- **Log normalizers** for codex, droid and acp:
  - Record real agent output as JSONL fixtures under `tests/fixtures/`.
  - Check the normalized entries, following the pattern in `claude.rs`.
  - Agents that aren't installed here (droid, and probably acp) need fixtures
    from upstream examples or from the user.
- **Slash-command parsing** for codex and opencode: table-driven tests.
- **`db/models/execution_process.rs`:** state transitions and the "latest
  process" queries, using the shared test pool.
- **`services/events/patches.rs` and `diff_stream.rs`:** patch generation, and
  diff streaming on a temporary repo.
- **`services/container.rs`:** the pieces that can be pulled out (cleanup
  decisions, choosing the next action). Larger lifecycle behaviour is covered by
  Phase 1.
- **`deployment` (199 lines, mostly a trait):** no direct tests. It is exercised
  through Phase 1.

## Phase 3: Frontend page tests and integration tests

The repo's rule is to extract pure logic into `utils/` first and test it there.
Only then write a smaller test that renders the page.

- **`ProjectTasks.tsx`:**
  - Pull the routing and layout decisions out into `utils/`. These cover board
    vs. task vs. attempt, panel modes, and phone tabs. `phoneBoardTab.ts` already
    covers part of this.
  - Render the page for each route with the network stubbed, and check what
    panels are shown.
- **Settings pages** (General, Agent, Project, MCP, Repos): load the config →
  edit → see the unsaved-changes state → save → check the request body; cancel →
  check the form resets. Use one shared test fixture for the config.
- **Lifecycle integration tests:** following the
  `VirtualizedList.integration.test.tsx` pattern, test switching between two
  attempts that share stores and streams. Check that nothing from attempt A
  reaches attempt B. This is the bug class behind the conversation collapse.

## Phase 4: End-to-end tests in a real browser

- Add Playwright as a devDependency at the repo root, under `e2e/`.
- **Never run these against the live server on :3333.** Its fd limit has been
  exhausted by automated page loads before.
- Instead, each run starts its own backend, built with `--features qa-mode`,
  plus a temporary `VK_ASSET_DIR`, a temporary git repo and a vite frontend.
- Scenarios:
  1. Create a project → create a task → start an attempt (mock agent) → logs
     stream in → send a follow-up → the card ends in In Review.
  2. Scroll stability in a long conversation: no jumps when a new entry arrives
     or a turn is collapsed. Click by coordinates, not `locator.click()`.
  3. Phone viewport (390×844, `isMobile`, `hasTouch`): navigation between board
     and task, the composer, and app height.
  4. A merge with a conflict, and how the UI reports it.
- **CI:** a separate `e2e` job. Building with cargo plus downloading Chromium
  adds several minutes. When it runs is an open question below.

## Phase 5: Coverage measurement

- **Frontend:** `vitest --coverage` (v8).
- **Rust:** `cargo llvm-cov --workspace`.
- To start with, report the numbers only, with no threshold gate. They replace
  the rough "does this file have a test" check above, and they decide what
  Phase 2 work comes next.

## Out of scope

- `ui-new` / Workspaces (it is dead on arrival; see `CLAUDE.md`).
- The `remote` crate, which needs Postgres. Pending a decision below.

## Decisions

1. Browser tests run on every PR and every push to main, as their own CI job.
2. The `remote` crate (the hosted service behind cloud projects and sharing) is
   out of scope: unused here, and excluded from the workspace anyway.
3. Coverage is reported, never enforced.
4. Executed in the order 0 → 1 → 3 → 4 → 2 → 5.

## How it went differently from the plan

- Phase 1 runs the real `server` binary as a child process per test instead of
  the router in-process: the server holds global state (cached profiles, model
  discovery, the config), and a separate process is isolated by construction
  and shares its sandbox with the browser tests.
- The switch-between-attempts integration test already existed
  (`VirtualizedList.integration.test.tsx`); the new integration test covers the
  board's task stream when switching projects instead.
