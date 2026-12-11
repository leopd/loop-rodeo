# Design: When an agent run ends, and the work it leaves running

Status: **implemented.** Runs last until the agent process exits; work they
leave running is tracked and shown with its command and running time; a run is
stopped only when it looks hung (15 minutes with no output and nothing running).
Scope: `crates/executors/src/executors/claude/protocol.rs`,
`crates/executors/src/executors/cursor.rs`,
`crates/executors/src/logs/stderr_processor.rs`,
`crates/local-deployment/src/container.rs` (exit monitor, hung-agent stop),
`crates/utils/src/background_processes.rs` (tracker),
`frontend/src/components/tasks/follow-up/BackgroundProcessesNotice.tsx`.

This note records how the agent CLIs VK drives actually behave around the end
of a turn — measured where possible, with sources where not — because that
behaviour changes from release to release and is expensive to rediscover.

## The problem

A Kanban card moves to In Review when its execution process finishes. Agent
CLIs increasingly let the model end its turn while work it started is still
running — a background shell, a test suite that outlived the foreground
timeout, a scheduled wake-up — and then start *another* turn when that work
finishes. VK used to assume one turn per process. With Claude Code that meant:

- the card sat in "In Progress", with a Stop button, for as long as the
  background work ran — forever, if it never ended;
- the later turns, including the agent's final reports, never reached VK
  (they were only in Claude's own transcript under `~/.claude/projects/`);
- questions the agent asked in those turns were auto-rejected, because nobody
  was reading the control channel.

## Decision

A run lasts **until the agent process exits**, for every agent. VK reads
everything the agent produces until then. VK does **not** let the user talk to
the agent while it waits on background work: a follow-up typed during that time
is queued, as it is for any running agent. Two alternatives were rejected:

- *End the run at the end of the turn and kill the agent* — simple and
  consistent, but kills "train this / watch CI and report back" work.
- *Keep the agent alive and accepting input while its jobs run* — the direction
  some CLIs are heading, but support differs between CLIs and between releases
  of each (see the survey below), and VK's value is a consistent interface over
  all of them. Deferred, not ruled out.

Work an agent leaves running is made **visible** rather than capped: training
or evaluating a network can legitimately take hours or days, so VK never stops a
job for running long. Instead the conversation shows "N background processes
running · Stop" above the follow-up box, and the user decides.

## How each agent CLI behaves

### Claude Code (pinned 2.1.311)

- In stream-json mode the CLI emits one `result` **per turn**. With a
  background task pending (a `run_in_background` shell, a foreground command
  moved to the background after its 10-minute timeout, `ScheduleWakeup`,
  `Monitor`) it stays alive after the `result`, and when the task finishes it
  runs a new turn on its own.
- The pending tasks are announced as
  `{"type":"system","subtype":"background_tasks_changed","tasks":[…]}`.
- It exits once stdin is closed and nothing is pending.
- While a *foreground* command runs it sends a `tool_progress` heartbeat every
  30 s. While waiting on *background* work it sends nothing.
- A resumed session that inherited a background shell from a previous process
  can start with an empty `result` (`num_turns: 0`,
  `"origin":{"kind":"task-notification"}`) before the real turn.
- Each Bash tool call runs as
  `bash -c source <snapshot> … && eval '<command>' < /dev/null …` in **its own
  session**, outside the agent's process group. Those processes survive VK's
  Stop, which only kills the agent's group.

VK's executor therefore keeps reading past every `result`, keeps stdin open
while `background_tasks_changed` reports pending tasks, closes it otherwise,
and ignores the empty task-notification `result`
(`claude/protocol.rs::on_result`).

### Cursor (`cursor-agent`, measured 2026-12-10)

Measured by driving the CLI exactly as VK does — its own process group, prompt
on stdin, `cursor-agent -p --output-format=stream-json --force --model auto` —
with process-table snapshots during the run (script in the appendix).

- **It is now Grok's CLI.** `cursor-agent` is a symlink to `agent-host`, which
  reports `grok 2.0.15 (public 1.0.106) [unified]`; Cursor's CLI docs redirect
  to docs.grok.com, which documents Grok's own flags. VK's invocation still
  works and the stream-json shape still matches VK's parser. There is no
  `--background-shell-timeout` flag in this version.
- **Background jobs:** the model backgrounds a command with
  `block_until_ms: 0`; the tool call completes at once. The CLI then **stays
  alive until the job ends**, runs one more turn, and exits with a single
  `result`. There is no `task_notification` event in stream-json. So "the run
  lasts until the process exits" already does the right thing.
- **Silence:** nothing is emitted while a command runs — a 75 s foreground
  command produced only `tool_call` `started` and `completed`. Text the agent
  writes *before* a tool call streams normally, but **the last message of a
  turn is held back when the CLI then waits on a background job**: it arrives
  only when the next turn starts. In one run, "the job has started" was written
  at ~7 s and delivered at 69 s, when the 60 s job finished. So during a
  background wait VK shows nothing at all, not even the agent's reply.
- **Partial output fixes the delay** (measured 2026-12-10), and VK now asks for
  it. The flag is spelled `--include-partial-messages` in Grok's help;
  `--stream-partial-output`, the original Cursor CLI's name, is also accepted
  and behaves the same, so VK passes that one to work with both. With
  it, text streams as `assistant` events carrying fragments ("The background
  job `sleep ", "60; echo done-marker", …), delivered as written, including the
  held-back message. Each message is then **repeated in full** as one more
  `assistant` event — sometimes immediately after its fragments, sometimes only
  after the next turn's thinking. Nothing in the event distinguishes a fragment
  from the complete repeat (both carry `timestamp_ms`; the very last message of
  a run has none). VK's parser already concatenates consecutive `assistant`
  events, so adopting the flag means dropping the repeat — otherwise it is
  appended to the fragments, or becomes a duplicate entry. The flag also turns
  coalesced thinking into many `thinking` deltas (1 event became 31), so more
  log rows per run.
- **Process tree:** `cursor-agent` (VK's process group) →
  `/bin/sh -c socket=$1 remove_after_exit=$2 stop_bound=$3 …` — a **shell host
  in its own session that lives for the whole run** → Grok's `node` runtime →
  per command `/bin/bash -O extglob -c … read -r -d '' __cursor_command <&5`
  in its own session → the command.
- **The command text is not in `ps`:** the shell reads it from fd 5. Background
  jobs get a record at
  `~/.grok/agent-host/projects/<cwd-slug>/terminals/<id>.txt` with `pid`,
  `cwd`, the exact `command`, `status`, `started_at`, `running_for_ms` and,
  when done, `exit_code`. Foreground commands get no record.
- **Stop kills its jobs:** VK's SIGINT to the agent's group made `cursor-agent`
  exit (code 130), and the shell host then killed the background job within
  ~9 s. Unlike Claude's, Cursor's jobs do **not** survive Stop. Nothing is left
  behind after a normal exit either.

### OpenCode (`opencode-ai@1.18.15`, measured 2026-12-10)

Measured by driving **VK's own OpenCode executor** — its real `spawn`, the log
it writes, its "run finished" signal, then the group kill VK's exit monitor
does — with process snapshots throughout. The probe is an ignored test:
`VK_PROBE_PROMPT='…' cargo test -p executors --lib opencode_run_probe --
--ignored --nocapture`.

- **Process tree:** `npm exec opencode-ai@1.18.15 serve` (VK's process group)
  → `opencode serve` → the MCP server (same group) and, per shell call,
  `/bin/bash -c <command>` in **its own session**. So the tracker sees
  commands the agent waits on, and the hung-agent stop holds off while they
  run. There is no long-lived machinery outside the group.
- **Silence:** nothing reaches VK while a command runs (a 60 s command: no
  events between "tool running" at 3.6 s and "completed" at 63 s).
- **Foreground timeout:** the shell tool **kills a command after 120 s**
  unless the agent asks for a longer timeout ("shell tool terminated command
  after exceeding timeout 120000 ms").
- **The run ends at the end of the turn.** VK's executor finishes at
  `session.idle` and VK kills the server's group. Version 1.18 has no
  background option on its shell tool and nothing wakes the agent later, so
  "the run lasts until the agent exits" changes nothing here.
- **Backgrounded jobs escape everything.** Asked to background a job, the
  agent ran `nohup sh -c '…' > out 2>&1 &`. The tool call's shell exited at
  once, and the job was **already reparented to init** (`ppid 1`, own session)
  1.4 s later — before the run even ended. It survived VK's group kill. It was
  a descendant of the agent for well under a second, so a tracker that relies
  on ancestry and polls every 5 s never sees it. The same applies to any agent
  that backgrounds with `&`/`nohup` inside an ordinary shell call. VK now finds
  such jobs by the execution id in their environment (see the tracker below);
  the probe confirms OpenCode's daemonized job is listed after the run ends.

### Other CLIs (from documentation and issue trackers, not measured)

VK ends these runs at the agent's own end-of-turn signal, so background work
cannot keep a card open today.

| CLI | Background shells | Wakes the agent when one finishes? | Where VK ends the run |
|---|---|---|---|
| Codex | yes ("background terminals", `unified_exec`) | no — the model polls | kills the process at `task_complete` |
| OpenCode 2.x | yes (`background: true`) | yes | `session.idle`, then kills the server |
| Gemini / Qwen (ACP) | yes (`is_background`) | only with `backgroundCompletionBehavior: inject` | ACP prompt request returns |
| Copilot (ACP) | yes (async / `detach: true`) | no (open request) | ACP prompt request returns |
| Amp, Droid | nothing official | — | the CLI exits |

Behaviour here changes quickly; re-check against the pinned version before
relying on a row.

## The background-process tracker

`crates/utils/src/background_processes.rs` reads the OS process table (`ps`,
plus `getsid()` for session ids) every 5 s and remembers every process that
**left a coding agent's process group** — the agents above start their tool
calls in sessions of their own, which is exactly what VK's Stop can't reach —
plus all of their children. It keeps following them after the agent exits and
is reparented away. Processes are identified by pid *and* start time, so a
recycled pid is never mistaken for a tracked one.

- **Found by environment, too.** Ancestry misses a job started with
  `nohup … &` from a shell that then exits: it is adopted by init (Linux
  re-parents orphans) within a second and is nobody's descendant by the next
  poll. So every execution is started with `VK_EXECUTION_ID` in its
  environment, which everything it starts inherits, and on Linux the tracker
  also claims any process whose `/proc/<pid>/environ` carries the id of a
  coding-agent execution. Scripts and dev servers have their own ids and are
  ignored. While the agent runs, processes in its own process group are the
  agent itself and are skipped; once it has exited, whatever is left in that
  group is a leftover and is shown. A process that clears its environment
  (`env -i`) escapes this; cgroups would not, if that ever matters.
- **One entry per session.** Each tool call runs in a session of its own
  (Claude's Bash calls, Cursor's command shells), so a session is a tool call:
  the list shows one line per session that has been around for 10 s.
- **Agent machinery is not a job.** Cursor's shell host and Grok's runtime also
  live outside the agent's group, in a session of their own, for the whole run.
  They are recognised by their command lines (`is_agent_machinery`), and are
  left out of the list, out of Stop, and out of "has jobs". Without this the
  hung-agent check could never fire for Cursor, and the UI would always report
  one background process.
- **The command shown is what the agent ran.** Claude's is in the process
  table, inside a shell wrapper the UI strips. Cursor's is not (it arrives on
  fd 5): for background jobs it is read from Cursor's terminal record, and
  otherwise the command's child process stands in.
- **Running time** comes from the process's real start time (`ps -o lstart`).
  The collapsed line shows the oldest job's, so a job that should have finished
  hours ago stands out; expanded, every job shows its own, next to the full
  command, wrapped rather than truncated.
- Its Stop sends SIGTERM, then SIGKILL to whatever is left after 30 s.
  Tracking is in memory: a VK restart forgets processes from earlier runs.
  Unix only.

An ignored test runs the real Cursor CLI against the tracker:
`cargo test -p utils --lib live_cursor -- --ignored --nocapture`.

## The hung-agent stop

A coding agent is stopped as if the user pressed Stop, with a note in the
conversation, once it has produced **no output for 15 minutes with nothing it
ran still running** (`container.rs::AGENT_HUNG_AFTER`). Waiting on a job is not
hanging, however long the job takes — training runs go on for days — and
agents say nothing while they wait, so jobs, not output, tell the two apart.
The timer restarts whenever output arrives or the tracker reports a job, so an
agent gets the full 15 minutes after its last job ends.

The check relies on the tracker seeing the agent's work. That holds for
Claude, Cursor and OpenCode, whose commands leave the agent's process group.
Not verified for the other CLIs: if one runs a long command inside its own
process group *and* reports nothing while it runs, it would be stopped after
15 minutes. Jobs an agent daemonizes with `&`/`nohup` are invisible to the
tracker (see OpenCode above).

## Stderr order

Each executor's stderr used to be normalized by a task of its own, racing the
stdout loop for entry indices. Live this is invisible, but when a finished
conversation is rebuilt from the stored log the stderr task wins, and stderr —
including the hung-agent note — lands at the top of the response. All
executors now handle stderr inline: Claude and Amp in their stdout loop, the
others through `stdout_lines_with_inline_stderr`.

## Pitfalls found on the way

- **Reproduce I/O races on a real disk.** `/tmp` is tmpfs on the development
  machine, so `fsync` is free and timing windows that exist on ext4 vanish.
- **SQLite update hooks fire before commit.** The event service reads the row
  back from the hook on another connection; in rollback-journal mode that read
  could see the pre-update row and broadcast it as current ("running" after the
  process finished). It now waits for the commit first
  (`services/events.rs::wait_for_commit`).
- **Subscribe before you snapshot.** The live event streams used to read their
  initial snapshot before subscribing, losing changes committed in between.
- **Different sockets, no ordering.** The conversation's log stream and the
  process statuses arrive on separate websockets; UI derived from both must
  redraw when either changes.

## Appendix: measuring an agent CLI the way VK runs it

A nested agent CLI usually can't authenticate from inside a VK agent session;
run this from a normal terminal, in a scratch git repo, on a real disk. It
starts the CLI in its own process group (as `command_group::group_spawn` does),
writes the prompt to stdin, timestamps every stdout line, and snapshots the
process tree at the given times.

```python
import os, subprocess, sys, threading, time

prompt, out, snaps, limit = sys.argv[1], sys.argv[2], sys.argv[3], float(sys.argv[4])
t0 = time.time()
p = subprocess.Popen(
    ["cursor-agent", "-p", "--output-format=stream-json", "--force", "--model", "auto"],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    process_group=0,
)
p.stdin.write(prompt.encode())
p.stdin.close()
log = open(out, "w")

def read():
    for line in p.stdout:
        log.write(f"{time.time() - t0:7.1f}\t{line.decode(errors='replace')}")
        log.flush()

threading.Thread(target=read, daemon=True).start()
for at in map(float, snaps.split(",")):
    while time.time() - t0 < at and p.poll() is None:
        time.sleep(0.2)
    tree = subprocess.run(["ps", "-eo", "pid,ppid,pgid,sid,etimes,args", "--forest"],
                          capture_output=True, text=True).stdout
    log.write(f"{time.time() - t0:7.1f}\tPS\n{tree}\n")
while p.poll() is None and time.time() - t0 < limit:
    time.sleep(0.2)
if p.poll() is None:
    os.killpg(p.pid, 9)  # hard limit; to mimic VK's Stop, send SIGINT, SIGTERM, SIGKILL 2 s apart
log.write(f"{time.time() - t0:7.1f}\tEXIT\t{p.poll()}\n")
```

For example: `python3 drive.py 'Start this exact shell command as a background
job: sleep 100; echo done. Do not wait for it. Reply with only STARTED.' out.log
20,60 300`.

## Sources

- Cursor forum, print mode and background shells (staff-confirmed):
  https://forum.cursor.com/t/cli-print-mode-a-background-shell-the-agent-killed-itself-starts-a-new-turn-and-that-turns-text-is-glued-onto-the-answer/178579
- Cursor forum, commands past the ~30 s window move to the background:
  https://forum.cursor.com/t/foreground-shell-commands-trigger-an-automatic-extra-agent-request-after-the-main-turn-finishes/172103
- Claude Code headless background-task issues:
  https://github.com/anthropics/claude-code/issues/85129,
  https://github.com/anthropics/claude-code/issues/89495,
  https://github.com/anthropics/claude-code/issues/94392
- Codex background terminals: https://github.com/openai/codex/issues/29865,
  https://github.com/openai/codex/issues/32188
- OpenCode tools (background shell): https://opencode.ai/docs/tools/
- Gemini CLI shell tool: https://geminicli.com/docs/tools/shell/
- Copilot CLI: https://github.com/github/copilot-cli/issues/5293,
  https://github.com/github/copilot-cli/issues/5430
