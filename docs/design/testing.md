# Testing

Status: current
Scope: everything under `pnpm run test`, `pnpm run test:e2e`, `pnpm run coverage`,
and `.github/workflows/{test,coverage}.yml`

How the test suite is laid out, how to run each layer, and the rules that keep
the slow layers from touching a real install. The plan that produced most of
this is in `docs/design/test-plan.md`; `CLAUDE.md` has the day-to-day
conventions for writing frontend tests.

## The layers

| Layer | Where | Runs against | Speed | Command |
| --- | --- | --- | --- | --- |
| Frontend unit and component tests | `frontend/src/**/*.test.ts(x)` | jsdom, mocked API | ~1 min for all | `pnpm run frontend:test` |
| Frontend integration tests | `*.integration.test.ts(x)` | real hooks, stores and lists; only the network faked | in the above | same |
| Rust unit tests | `#[cfg(test)]` modules, `crates/{git,services}/tests` | in-memory SQLite, temp git repos | seconds | `cargo test --workspace` |
| API tests | `crates/server/tests/api/` | the real `server` binary, one per test, sandboxed | ~1.5 s for all | `cargo test -p server --test api` |
| API tests with agent runs | `crates/server/tests/api/{attempts,mcp_workspace,looptags}.rs` | as above, `qa-mode` build (mock agent) | ~4 s | `pnpm run backend:test:agents` |
| Browser tests | `e2e/tests/*.spec.ts` | Chromium + the real server, `qa-mode`, one per test | ~20 s, plus builds | `pnpm run test:e2e` |
| Visual comparison (on demand) | `e2e/visual/` | as above, two frontend builds | ~2 min, plus builds | `pnpm run test:visual [ref]` |

`pnpm run test` runs the first five. The browser tests are separate because
they need a frontend build and a `qa-mode` server build first; run them when
you touch the conversation view, layout, the phone UI, or anything an agent run
goes through.

## The sandbox (API and browser tests)

Both start the real server as a child process and talk to it over HTTP. Each
test gets a fresh directory (under `/var/tmp`, which is on disk; `/tmp` is tmpfs
on Linux, where fsync is free and SQLite commit races never show up). The
server is pointed into it with:

- `LR_ASSET_DIR`: config, database, profiles (`utils::assets::asset_dir`)
- `LR_TEMP_DIR`: worktrees (`utils::path::get_vibe_kanban_temp_dir`)
- `LR_CACHE_DIR`: image cache (`utils::cache_dir`)
- `HOME` / `XDG_*`: anything an agent or git would read from home
- `BACKEND_PORT=0`, `HOST=127.0.0.1`: **this matters under LR**, where the
  shell inherits `BACKEND_PORT` set to the user's live server port.
- No `DBUS_SESSION_BUS_ADDRESS` / `DISPLAY`: otherwise a finished run pops a real
  desktop notification.
- `LR_*` variables of the agent running the tests are removed.

The starting `config.json` is the server's own default (a throwaway server
writes it once per run), with onboarding done and sounds and
notifications off.

### Agents are always the mock

Agent runs use the QA mock (`crates/executors/src/executors/qa_mock.rs`), which
only exists in a `qa-mode` build: with `--features qa-mode`, every executor is
replaced by it. It prints ten Claude-format log lines, creates
`qa_created_<uuid>.txt`, and, if it finds at least two files with a source
extension (`rs ts js txt md json`), deletes one and edits another at random.
Test repos therefore hold only extension-less or `.csv` files, so the mock's only
change is the new file and merges stay predictable.

- `LR_QA_MOCK_LINE_DELAY_SECS` sets the gap between log lines (default 1 s).
  The harnesses set 0; a test that needs to watch output stream in sets it
  higher (`test.use({ lrEnv: … })` in Playwright, `TestServer::start_with` in
  Rust).
- A prompt containing `[qa-mock:ask]` makes the mock call the MCP server's
  `ask_user_question` tool first and then go quiet for
  `LR_QA_MOCK_ASK_PAUSE_SECS` (default 30), the way an agent blocked on a
  question does. `mcp_workspace.rs` uses it to drive the whole question round
  trip: MCP call, question on the tool entry, answer through
  `/api/approvals/{id}/respond`, answer back to the agent.
- Looptags (`looptags.rs`, `e2e/tests/looptags.spec.ts`): definitions go
  in the user scope, which in the sandbox is `<asset dir>/looptags`
  (`LR_LOOPTAGS_USER_DIR` overrides it). A looptag agent is the mock too;
  `[qa-mock:ask]` in a looptag's prompt keeps it alive long enough for a
  test to call `tell_agent` as that agent, through an MCP server started
  with its `LR_SESSION_ID`. `LR_LOOPTAG_SECONDS_PER_MINUTE` shortens a
  timer hook's minute to that many seconds and makes the timer tick every
  second, so a timer test takes seconds.
- The Rust agent tests are compiled only with `qa-mode`, so a normal build
  can't run a real agent from them.
- The browser tests run `target/e2e/server`, a copy made by
  `scripts/e2e.sh` right after the `qa-mode` build, so a later ordinary
  `cargo build` can't swap in a binary with real agents. As a second guard the
  server's `PATH` has no `npx`, which every real agent needs.
- `qa-mode` also replaces repo discovery (`list_git_repos`) with cloning two
  BloopAI repos from GitHub. Tests create projects through the API with a local
  repo path and never open the repo picker.

### Never against the live server

None of this connects to the server on :3333. A few dozen automated page loads
against it once exhausted its file descriptors and took the user's UI down (see
the websocket fd leak notes). If you need real data, copy the database into a
sandbox and point `LR_ASSET_DIR` at the copy.

## Recorded agent sessions

The mock above stands in for agents in the API and browser tests, so those
never see what a real CLI prints. That is covered one layer down: real
sessions recorded from the pinned CLIs and replayed through each executor's
log normalizer.

- `crates/executors/src/recording.rs` holds `#[ignore]`d recorders. Each one
  runs a real agent through its LR executor (`spawn`, then `spawn_follow_up`)
  on a throwaway git repo and writes the raw stdout lines to
  `crates/executors/src/executors/<agent>/fixtures/*.jsonl`, with the repo
  path replaced by `/tmp/wt` and the home directory by `/home/user`.
- The replay tests sit next to each normalizer (`recorded(...)` in
  `opencode/normalize_logs.rs`, `recorded_sessions` in `claude.rs` and
  `antigravity.rs`, and the Codex ones in `codex/normalize_logs.rs`).
- Each agent's `fixtures/RECORDED_WITH` names the package and version its
  recordings came from (`opencode-ai@1.18.15`). The recorders write it.

### Fixtures must match the pin

**Bumping an agent's pinned CLI version includes re-recording its fixtures,
in the same change.** A bump is not finished until `RECORDED_WITH` names the
new version. Old fixtures pass against new code only because they are old:
the point of them is to catch what the new CLI prints differently.

1. Bump the pin (`base_command()` / `OPENCODE_BASE_COMMAND` / …).
2. Run every recorder for that agent (commands below). They overwrite the
   fixtures and `RECORDED_WITH`.
3. Review the fixture diff, then run
   `cargo test -p executors --lib recording::dump_fixtures -- --ignored --nocapture`
   to see what the normalizer now makes of each one.
4. Run the replay tests. A failure is either a real change in the CLI (fix
   the normalizer, and keep the test) or an expectation tied to the model's
   wording (loosen it). Don't just rewrite expectations to match.
5. Check the recordings didn't capture anything private and commit them with
   the bump. The recorder replaces the repo path, home directory, login
   name, account email and organization, but grep for your name and email
   anyway: new CLI versions add new fields.

If you can't record (the CLI isn't logged in, a provider is out of quota),
**stop and say so; don't land the bump without fixtures.** A recording of the
failure is still worth keeping as its own fixture, but it doesn't replace the
session recordings.

Codex has no recorder yet; its fixtures were captured by talking to the CLI
directly (`docs/design/codex-app-server.md`), and the same rule applies.
Cursor and Antigravity aren't pinned (they use the installed `cursor-agent`
and `agy`, which update themselves), so their fixtures have no
`RECORDED_WITH`; re-record them when their output changes.

```bash
LR_RECORD=1 cargo test -p executors --lib recording::claude -- --ignored --nocapture --test-threads=1
LR_RECORD=1 cargo test -p executors --lib recording::opencode -- --ignored --nocapture --test-threads=1
LR_RECORD=1 cargo test -p executors --lib recording::antigravity -- --ignored --nocapture --test-threads=1
```

Without `LR_RECORD=1` the recorders skip, so a stray `--include-ignored` run
can't overwrite the committed fixtures. They need the network and a logged-in
CLI, and spend model requests (OpenCode's `opencode/*-free` models need no
login). Run them from a normal terminal or an agent session alike: they drop
inherited `CLAUDE*` variables, because a Claude Code started from inside
another Claude Code session treats itself as that session's child and fails
to log in on its own.

They are isolated so nothing can reach a running LR server:

- Agents get this checkout's `mcp_task_server` (the recorder builds it and
  points `mcp_config::MCP_BINARY_DIR_FOR_TESTS` at it; a test binary has no
  sibling, and the fallback would be the published `vibe-kanban` npm
  package), with `VIBE_BACKEND_URL` set to a port nothing listens on. The
  server starts and lists its tools, so init reports it `connected`, but any
  tool call fails.
- Claude also runs with `--strict-mcp-config --setting-sources project`: no
  other MCP servers, and none of your settings, hooks or plugins. OpenCode
  gets an empty `XDG_CONFIG_HOME`.
- Antigravity can't be isolated that way (`--gemini-dir` also moves its
  login), so its recorder refuses to run while
  `~/.gemini/config/mcp_config.json` has an enabled `vibe_kanban` entry;
  disable it with `agy mcp disable vibe_kanban` for the recording. agy has no
  pinned version (it updates itself), so re-record when its output changes;
  the current fixtures are from agy 1.6.5.
- The approval stand-in approves every tool and answers every question with
  its first option, as the app's approval service would after a click.
  Claude's `AskUserQuestion` comes through the tool-approval call, so it is
  answered there too; a bare "approve" reads to Claude as "unanswered".

Failures are worth keeping as fixtures too: an expired Claude login, an
OpenCode provider over quota and one whose login can't be refreshed are
recorded and tested.

What the first recordings found, all hidden by hand-written fixtures:

- OpenCode: streamed reasoning shown twice (once as the reply), an "unknown
  event" notice on every run, every token count twice.
- Claude: a CLI error (expired login) shown as a reply from a model called
  `<synthetic>`; Haiku 5.5's hidden thinking shown as empty rows; and an
  answered question reloading unanswered. The approval service marks the
  live card answered only in memory, and a finished run is re-normalized
  from the saved log, so the normalizer now applies the saved
  `approval_response` itself.
- Claude Code 2.1.311 has no Grep, Glob or TodoWrite tool (search and
  listing go through Bash), so LR's handling of those no longer runs against
  the pinned CLI.

## Browser tests

`e2e/` is its own pnpm workspace package (Playwright 1.65.1, Chromium only).

- `support/server.ts`: `LrServer` starts and stops the sandboxed server, and
  has API helpers (`createProject`, `createTask`, `startAttempt`, `followUp`,
  `waitForIdle`, `git`).
- `support/fixtures.ts`: the `lr` fixture, one server per test; its log is
  attached to the report when a test fails. `lrEnv` passes extra environment.
- Two projects: `desktop` (1440×900) and `phone` (390×844, touch, mobile).
  `phone.spec.ts` runs only on `phone`. It is Chromium emulating a phone, not
  Safari, so the iOS keyboard notes in `phone-layout.md` still need a device.
- In CI: one retry, so a flake is reported as "flaky" instead of failing the
  run; traces, screenshots and video are kept for failures and uploaded with
  the HTML report.

Writing them:

- Wait for what the user would see (`expect(…).toBeVisible()`), never for a
  fixed time. The scroll tests are the exception: they let the list settle
  before measuring, because "nothing moved" has no event to wait for.
- Click by coordinates (`page.mouse.click`) when measuring scroll:
  `locator.click()` first scrolls its target into view, which looks exactly
  like the app jumping.
- Kanban columns carry `data-column-id="<status>"`.
- The task form has no dialog role; find its fields by placeholder.
- Check the test can fail. For the scroll tests that meant rebuilding the
  frontend with the follow-output logic broken both ways; the first version of
  the "stays pinned" test passed either way, because a zero-delay reply lands
  in one burst while earlier turns collapse.
- `E2E_SKIP_BUILD=1 pnpm run test:e2e` reuses the last build;
  `pnpm run test:e2e -- -g merge` passes arguments to Playwright.
- In debug builds the server serves `frontend/dist` from disk at runtime
  (rust-embed), from the checkout it was built in. It doesn't follow a
  symlinked `dist`.

## Visual comparison

Not a test: a report for checking a styling change by eye. `pnpm run
test:visual [ref]` builds the frontend from `ref` (default: where the branch
left `main`, in a temporary git worktree) and from the working tree, then
`e2e/visual/screens.spec.ts` seeds one sandboxed server per device (desktop
and phone) and shoots each scene (board, task, diffs, dialogs, settings; light
and dark) once per build. `page.route` serves the build's static files and
passes `/api` through, so both shots of a scene see the same data, and the
clock is frozen. Two runs of the same build come out pixel-identical, except
that a relative time ("just now" / "1m ago") can tick over between two shots:
the app measures its offset from the server clock on each load.
`report.mjs` writes
`index.html`: each scene side by side, hover to flip, a diff image, most
changed first. With `VISUAL_STYLES=1` each shot also saves every element's
computed style, for finding which element and property a difference comes
from (elements match by DOM order, as the builds render the same DOM).

Chromium is started with `LocalNetworkAccessChecks` off: a page served by
`route.fulfill` counts as public, and its websockets to 127.0.0.1 are blocked
otherwise.

## CI

`.github/workflows/test.yml` runs on every pull request and on every push to
`main`:

- **test**: frontend lint, i18n check, prettier, tsc (frontend and e2e),
  Vitest; `cargo fmt`, generated types and SQLx cache checks, clippy (with and
  without `qa-mode`), `cargo test --workspace`, the agent API tests.
- **e2e**: builds the frontend and the `qa-mode` server, installs Chromium, runs
  Playwright, and uploads the report.

The jobs run in parallel on `ubuntu-latest`. Nothing is a *required* check
unless branch protection makes it one. The repo is private, so these use the
account's Actions minutes, roughly two Rust builds per run.

`.github/workflows/coverage.yml` runs on pushes to `main` and on demand. It
writes the numbers to the job summary and uploads HTML reports, and never fails
on a low number.

## Coverage

`pnpm run coverage` (or `-- frontend` / `-- rust`) produces:

- `frontend/coverage/index.html`: V8 coverage of `frontend/src`, without tests
  and `ui-new`.
- `target/coverage/html/index.html`: `cargo llvm-cov` over the workspace tests
  plus the `qa-mode` API tests. The `server` and `mcp_task_server` processes
  those tests spawn are instrumented too, so route handlers and MCP tools
  count; `target/coverage/summary.txt` has the totals line.

Both leave out the dormant client of the deprecated hosted service (see
CLAUDE.md): remote client, cloud migration, organizations, sign-in, and the Rust side
also leaves out the deprecated `review` CLI crate. The lists
are in `frontend/vitest.config.ts` and `scripts/coverage.sh`.

The frontend also leaves out files that sit outside `ui-new/` but are only
imported from it, so the classic UI never runs them (`useCreateModeState`,
`CreatePRDialog`, `SequenceTracker`…). That list is hand-kept: a file that
gains a classic-UI importer should come off it. To regenerate it, walk the
imports from `src/main.tsx` without following edges out of `ui-new` files;
whatever is left unreachable belongs on the list.

A process only writes its coverage profile when it exits normally, so the
harnesses stop what they start gracefully: the server gets SIGTERM (it shuts
down cleanly on it), `mcp_task_server` gets end-of-input, and either is killed
only if it hasn't exited within 10 s. Until this was fixed every server was
SIGKILLed and all route and MCP code read as untested.

There is no threshold, on purpose.

## Known gaps recorded as skipped tests

Real behaviours found while writing the suite and not fixed yet (each needs a
decision first), left as `it.skip` / `#[ignore]` tests that fail when enabled,
so a fix has a ready-made check:

- The board drops its tasks while the task stream reconnects
  (`useProjectTasks.integration.test.ts`). Upstream once fixed this and
  reverted the fix (b56662ea, 527993b6) without saying why.
- Codex: an approval request's entry has no tool call id, and an approved
  command is shown twice (`codex/normalize_logs.rs`).
- Droid: an "Error fetching session" stderr line trips a `debug_assert` in
  debug builds; ApplyPatch diffs are only read when the call id contains
  "ApplyPatch"; tool results are paired with calls in arrival order, not by id
  (`droid/normalize_logs.rs`). The id format and ordering are unconfirmed: no
  real Droid logs were available.
- Editor: a markdown table round-trips with its separator row doubled
  (`components/ui/wysiwyg/editor-config.test.ts`).

Found and fixed along the way, each with its test: unknown ids answering 500
instead of 404; diverged merges showing "internal error"; failed config saves
reported as saved; Project settings restoring the old name; MCP settings
saving one agent's servers into another's file; a new task bouncing back to
the board before the stream delivered it; event streams never resyncing after
the client fell behind; phantom +1/-1 line counts; ACP command titles keeping
their description; blank repo display names; the first reconnect waiting 2s;
OpenCode command sort order.
