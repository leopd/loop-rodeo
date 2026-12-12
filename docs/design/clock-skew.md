# Clock skew between browser and server

## What happened

On 2026-12-11 every recent timestamp in the UI read "just now" (prompt times,
"Finished … ago", kanban "last active"), while older ones looked right.

The server machine's clock was about 7h16m fast. Measured on the host:

- `date -u` said 04:51; Google, Cloudflare and GitHub `Date` headers and the
  hardware RTC all said 21:35.
- `chronyc tracking`: "System time : 26173 seconds fast of NTP time".
- The chrony journal showed the cause, twice in two days:
  "Forward time jump detected!", then "System clock wrong by -27058 seconds".
  chrony was slewing it back rather than stepping, which takes days.

Every timestamp the server wrote was therefore hours in the browser's future,
and `formatRelativeTime` shows a future time as "just now". The browser was on
a machine with a correct clock (the server only saw tunnelled 127.0.0.1
connections), so there was no single clock both sides shared.

`chronyc makestep` fixes the machine; it does not fix the data already
written, which stays hours in the future.

## The rules the code now follows

Clocks can be wrong by hours even with NTP running, so the code assumes they
are.

**Compare server timestamps against the server's clock.** The frontend measures
the browser-to-server offset (`GET /api/server-time`, see
`frontend/src/lib/serverClock.ts`) at startup, every 5 minutes, and whenever
the tab becomes visible (resume from sleep is when clocks jump). Then:

- Anything measuring a server timestamp against "now" uses `serverNow()`, or
  the `useServerNow` / `useSharedServerNow` hooks: relative times, run
  durations, scheduled-send countdowns, approval timeouts, background
  process ages.
- A time the user picks on their own clock becomes a server timestamp through
  `toServerTime()` (scheduled sends: "in 90m" means 90 minutes on the clock
  that will fire it).
- A server timestamp shown as an absolute time goes through `fromServerTime()`,
  so tooltips show the clock the user can see.
- `useNow` stays on the browser's clock, for things that are purely local
  (e.g. previewing a time the user is typing).

**Decide "latest" by insertion order, not by timestamp.** After a clock jumps
forward and is put right, rows written during the jump stay "latest" by time
for hours. Queries that pick the most recent row should `ORDER BY rowid DESC`
(SQLite assigns rowids in insertion order for our `BLOB PRIMARY KEY` tables).
`Task::find_by_project_id_with_attempt_status` does this for
`last_activity_at` and `last_attempt_failed`, with tests that simulate the
jump.

## Not yet done

Many other queries still pick "latest" or order by `created_at`, and so do
some frontend sorts. The conversation itself is ordered by execution process
`created_at` (`useExecutionProcesses`), so after a backward correction a new
turn would sort above turns written during the jump. Notable ones:

- `ExecutionProcess::find_latest_by_session_and_run_reason`,
  `find_latest_by_workspace_and_run_reason`, and the latest-coding-agent
  lookup behind `latest_executor_profile_for_session`
- `CodingAgentTurn::find_latest_session_info`, which picks the agent session
  a follow-up resumes
- the latest-session `executor` subquery and the workspace `is_errored` check
- `useExecutionProcesses` / `useConversationHistoryOld` sorting by `created_at`

Fixing the frontend sorts needs the insertion order exposed to the client
(e.g. a `seq` from `rowid` on `ExecutionProcess`).
