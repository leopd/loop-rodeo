---
status: first iteration implemented
---

# Design: Looptags

A first iteration is built, behind a setting that is off by default; see
"First iteration: what is built". Expect it to change: the ergonomics of
the tools and the frontmatter need real looptags to settle.

Where the design stands (2026-12-29):

- **Decided:**
  - Looptags are attached, detached and reordered only by the operator and
    by agents through tools, never by columns.
  - Triggers are deterministic. When several looptags act at one event,
    they act in the order they are listed on the card.
  - A hook normally starts a *looptag agent*: a new agent session in the
    card's workspace, sharing the main agent's worktree, which it may edit.
    It can run while the main agent is running.
  - Looptag agents are stored and shown like the main agent, and the
    operator can stop them and send them messages.
  - Definitions are directories under `.looprodeo/looptags/` (project) and
    `~/.looprodeo/looptags/` (user). User wins over project. Project
    definitions are read from the base branch.
  - Definitions name a model alias (`cheap`, `normal`, `strong`) that each
    LR instance maps to a concrete model.
  - The tools are general-purpose, in frontmatter and in agents' hands. LR
    doesn't prescribe how looptags use them, and audits what happened.
- **Open:** see "Open questions" at the end.
- **Not in the plan:** three hook kinds (`run`, `judge`, `tell`), with LR
  reading a verdict out of a judge and acting on it. Kept under
  "Alternative, not in the plan", because the reasoning explains what the
  current direction gives up.

## First iteration: what is built

Behind the **Looptags (experimental)** setting (Settings → General, off by
default). The user guide is `docs/core-features/looptags.mdx`. Where the
build settled something the sections below left open, or departed from
them, it says so here.

**Code.**

| Piece | Where |
|---|---|
| Tables: attached looptags, the record, waiting messages; sessions marked as looptag agents | `crates/db/migrations/20261229000001_add_looptags.sql`, `crates/db/src/models/looptag.rs` |
| `LOOPTAG.md` parsing, the catalog (user, project at the base branch, built-in), aliases, prompt assembly | `crates/services/src/services/looptags/` |
| The runtime: firing, gates, the turn-end batch, delivery, the timer, the tools, caller identity | `crates/local-deployment/src/looptags.rs` |
| Hooks into the end of a run, commits, prompt layers, turn-start text | `crates/local-deployment/src/container.rs`, `crates/services/src/services/container.rs` (`turn_start_text`) |
| HTTP routes for the UI and the MCP server | `crates/server/src/routes/looptags.rs` |
| MCP tools | `crates/server/src/mcp/task_server.rs` (`LOOPTAG_TOOLS`) |
| Built-in looptags: `review`, `tests-pass`, `plan`, `implement`, `status-keeper` | `assets/looptags/` |
| Classic UI: the card's looptag bar, looptag agent tabs and banner, the record, alias settings and the alias dialog | `frontend/src/components/looptags/`, `frontend/src/pages/ProjectTasks.tsx` |
| Tests | `crates/server/tests/api/looptags.rs` (mock agent), `e2e/tests/looptags.spec.ts`, unit tests beside each module |

**Decisions made while building.**

- **A looptag agent is marked on its session** (`sessions.looptag_name`,
  `looptag_attachment_id`), not by a new run reason. Its runs are ordinary
  coding-agent runs, so logs, normalizers, the hung-agent stop and the
  background-process tracker all work unchanged; the code that must treat
  it differently asks the session. `Session::find_latest_by_workspace_id`
  returns only main sessions, which keeps every "the card's agent" lookup
  (scripts, PR descriptions, follow-ups) on the main agent, and the
  sessions list puts main sessions first.
- **Turn-start text is put at the start of the turn's prompt**, under
  "# Looptag instructions", not in the system prompt: most executors read
  the system prompt only at the start of a session.
- **Fresh or persistent, per hook** (`agent_session: fresh | persistent`,
  default fresh). A persistent looptag agent continues its attachment's
  last session at each firing (a follow-up in that session), so it
  remembers what it found before. It starts a new session when there is
  none yet, or when the model now maps to a different agent CLI, which
  can't resume another CLI's session. Detaching and re-attaching starts
  over. The record says whether each firing resumed.
- **The operator speaking wins.** A message from the operator to the main
  agent (sent or queued) cancels a turn-end batch in progress, wakes
  "once per operator message" hooks, and carries any waiting looptag
  messages after the operator's own text.
- **The turn-end batch is held in memory.** After a restart mid-batch the
  card stays In Progress until something else moves it; attachments,
  messages and the record are in the database.
- **The card is finalized once,** when the batch is done, nothing is
  waiting to be delivered, no firing is paused and no looptag agent is
  running. A timer's looptag agent that ends later delivers its messages
  but doesn't finalize the card a second time.
- **Timers fire only for cards In Progress**, in their newest
  attempt. In Review means the card is waiting for the operator, so its
  timers rest until it is back in progress. They touch their schedule even
  when a `when` condition or gate
  holds them back, so a closed gate isn't rerun every tick.
- **`get_session_log` returns turns**: the message each turn was given and
  the agent's final reply, from `coding_agent_turns`. Tool calls in between
  are not included.
- **`get_diff` from frontmatter is computed with git** against the merge
  base with each repo's base branch, tracked files only. Agents calling it
  through MCP get the existing `get_diff`, which matches the diff panel.
- **A gate's `./script` is rewritten** to the definition's directory,
  written out to a temporary directory at each firing, with
  `LOOPTAG_DIR` set. The gate runs in the defining repo's checkout
  (project scope) or the attempt's single repo.
- **Repos have no explicit order yet.** Project definitions are read in
  the order repos are listed today, by display name. An explicit,
  operator-set repo order is its own task ("Explicit repo order for
  projects"), going to `main` separately; looptags will use it.
- **Caller identity** follows the measurements in `mcp-auth.md`: the
  session ID if the CLI passed `LR_SESSION_ID` on, else the MCP server's
  ancestors matched against the agents LR started, else the only agent
  running in the workspace. A caller that can't be identified is treated
  as the main agent, so it can't use `tell_agent` or `stop_agent`.
- **Tests**: `LR_LOOPTAG_SECONDS_PER_MINUTE` shortens a timer's minute and
  makes the timer tick every second (`testing.md`).

### Definition reference

`LOOPTAG.md` frontmatter, as parsed (`definition.rs`, unknown keys are
errors):

```yaml
name: review               # optional; must match the directory name
description: One line for the UI and looptag_list
model: strong              # same (default) | cheap | normal | strong | EXECUTOR[:VARIANT]
max_firings: 4             # per attachment, default 10; at the cap LR detaches it
turn_start:                # standing text added to every main-agent turn
  prompt: start.md         # optional; default: the body
turn_end:                  # after a main-agent turn that ends on its own
  session: agent           # agent (a looptag agent, default) | main (a follow-up)
  agent_session: fresh     # fresh (new session each firing, default) | persistent
  gate: ./check.sh         # optional; fires only when it exits non-zero
  gate_timeout_secs: 600
  repeat: once_per_operator_message   # or every_turn
  tools:                   # run before any agent starts; results go in the prompt
    - get_task
    - get_diff
    - looptag_attach: {name: implement}
  prompt: end.md           # optional; default: the body
timer:                     # same keys as turn_end, minus repeat, plus:
  every_minutes: 10
  when: any                # any | idle | running (the main agent)
```

A hook whose prompt is empty runs its tool calls and starts no agent. The
tools are `looptag_list`, `looptag_attach`, `looptag_detach`,
`looptag_move`, `get_task`, `set_status_summary`, `get_session_log`,
`get_diff`, `tell_agent` and `stop_agent`. Prompt variables:
`{{looptag}}`, `{{firing}}`, `{{max_firings}}`, `{{trigger}}`,
`{{gate.output}}`, `{{gate.exit_code}}`, and the standard prompt
variables (`{{task_title}}` and the rest, `agent_prompt.rs`).

## Terms

- **Looptag:** a named piece of orchestration attached to a card. A card
  carries an ordered list of them, shown as tags.
- **Looptag definition:** the directory that defines a looptag: a
  `LOOPTAG.md` and any supporting files.
- **Main agent:** the agent working on the card, in the card's main session.
- **Looptag agent:** an agent session that a looptag starts in response to
  one of its hooks. It works in the same workspace as the main agent, and
  may run at the same time.
- **Firing:** one occurrence of a looptag's hook.

The invented word is deliberate: "loop" means too many things in ordinary
English and in code. For the same reason, file locations spell out
`.looprodeo`: "LR" is too common an abbreviation. Looptags are unrelated to the existing `Tag` model
(`crates/db/src/models/tag.rs`), which holds reusable text snippets for
prompts.

## Concept

A looptag registers hooks on the card's lifecycle and reacts to them:

- **Triggers:** start of a main-agent turn, end of a main-agent turn,
  periodic (while an agent runs, or while the card sits in a column), card
  enters or leaves a column, and perhaps PR/CI events.
- **Actions:** send the main agent a follow-up, stop it, move the card, set
  the card's status summary, notify the user, attach, detach or reorder
  looptags, create cards.

Because a looptag can detach itself and attach the next one, a chain of
looptags can carry a card through its whole lifecycle (plan → implement →
PR → CI → merge → clean up) without the user moving it.

Looptags are attached, detached and reordered only by the operator and by
agents. Columns do not attach looptags: the fixed column set (Todo, In
Progress, In Review, Done, Cancelled) is too rigid to carry that meaning.
User-defined columns could change this later, but we don't start there.

Definitions live on the filesystem, in the user's home directory, in the
project's repo, or shipped with LR (see "Where definitions live").

Existing pieces a looptag runtime would build on: `scheduled_follow_up.rs`
(timed follow-ups), `queued_message.rs`, `pr_monitor.rs` (PR status polling,
already moves cards to Done on merge), the end-of-run detection in
`agent-run-lifecycle.md`, and the MCP tools in `agent-introspection-tools.md`.

## What looptags could be used for

### Quality gates (end-of-turn)

1. **Tests must pass.** When the agent ends its turn, run the test command. If
   it fails, send the output back as a follow-up. After N failed rounds, stop,
   set the summary to "stuck on failing tests", and move to In Review.
2. **Lint / typecheck / format gate.** The same, for `pnpm run check`,
   `cargo clippy` and so on. Cheap, so it can run every turn.
3. **Independent review.** At turn end, run a separate reviewer agent (or
   `/code-review`) over the diff and feed its findings back to the author
   agent. Repeat until the reviewer finds nothing, up to a cap.
4. **Repro first.** For bug cards, require a failing test before the fix. The
   looptag checks that the new test fails on the target branch and passes on the
   card's branch.
5. **Tests can fail.** Mutate or revert the code under test and confirm the new
   tests go red. This is the CLAUDE.md "check that a test can actually fail"
   rule, enforced by a looptag.
6. **Path-triggered rules.** "If the diff touches `executors/`, `docs/design/`
   must be updated too." Enforces repo conventions that agents tend to forget.

### Persistence ("Ralph" loops)

7. **Keep going until done.** On turn end, evaluate a completion check (a
   script's exit code, or a checklist file with no open items). If it is not
   met, re-prompt with "continue". Capped by turns, time, or cost.
8. **Work through a checklist.** The agent takes one item from a `TODO.md` per
   turn, so each turn starts with fresh context. Useful for big mechanical
   migrations.

### Lifecycle orchestration (moving cards)

9. **Plan, then implement.** A `plan` looptag tells the agent to produce only a
   plan, then moves the card to In Review as "awaiting plan approval". When the
   user approves (moves it back to In Progress, or replies), `plan` detaches
   and attaches `implement`.
10. **Ship it.** After implementation passes the gates: push, open a PR, then
    swap in a `babysit-ci` looptag.
11. **Babysit CI.** Periodically check CI on the PR. Feed failures back to the
    agent. When CI is green, move to In Review and notify the user.
12. **Respond to review comments.** Poll the PR for new review comments and
    send them to the agent as a follow-up.
13. **Stay rebased.** Periodically check how far the branch is behind its
    target. On conflicts, or when it is too far behind, ask the agent to rebase.
14. **Clean up on merge.** On Done: delete the worktree and branch, detach
    everything, and archive the card.

### Supervision while the agent runs (periodic)

15. **Stuck watchdog.** No output for N minutes, or the same failing command
    repeated K times: nudge the agent, then stop it. Complements the
    hung-agent stop in `agent-run-lifecycle.md`.
16. **Budget cap.** Wall-clock time, turns, tokens or dollars. At the cap, ask
    the agent to write a summary, stop it, and move the card to In Review.
17. **Scope guard.** Watch the diff. Warn the agent if it edits files outside
    an allowed set, or the diff grows past a size limit.
18. **Keep the card current.** If the agent hasn't called
    `set_status_summary` for a while, prompt it to, or generate a summary
    from the transcript.
19. **Escalate unanswered questions.** If the agent has been waiting on an
    approval or question for more than X minutes, send a push notification.

### Multi-agent

20. **Second opinion.** Run the same task with another executor (Claude and
    Cursor, say), then have a judge agent compare the results or merge them.
21. **Cross-model review.** One model writes, another reviews (combines with
    #3).
22. **Fan-out.** After planning, create one child card per subtask, each with
    its own `implement` looptag. The parent looptag periodically checks the
    children and moves the parent on when all of them are Done.

### Recurring and non-code work

23. **Recurring chores.** "Bump dependencies every Monday." On Done, the looptag
    moves the card back to Todo after a week and starts it again.
24. **Flaky test hunter.** Periodically run a test suite many times and open a
    card for each flake it finds.
25. **Capture learnings.** On Done, ask the agent to write what it found to
    `docs/design/` before the worktree is deleted.
26. **Pair mode.** After every turn, move to In Review and notify. Never
    auto-continue. Useful as an explicit default for sensitive work.

## Deterministic or stochastic?

The biggest design question: how much of a looptag's logic is scripts, and how
much is LLM prompts?

### Where the question actually applies

"Looptag logic" covers four separate decisions. Each can go either way:

| Decision | Example | Script | LLM |
|---|---|---|---|
| **When** to fire | "end of turn", "every 5 min while running" | natural | no reason to |
| **Whether** a condition holds | "tests pass", "is the plan any good?" | when it's measurable | when it needs judgment |
| **Which** action to take | continue, stop, move, swap looptags | from a fixed table | choose from a list |
| **What** to say to the agent | follow-up message text | template plus pasted output | free text |

Asking "scripts or prompts?" once for a whole looptag is the wrong granularity. A
good tests gate is a script check, a fixed action table, and a templated
message, with no LLM call of its own. The working agent it messages is
already the stochastic part.

### The case for scripts

- **The reason looptags exist.** Agents announce "done" when they aren't: tests
  not run, half the checklist ignored, a claimed fix that doesn't fix
  anything. A looptag that asks an LLM whether the work is done brings the same
  failure back one level up. A test exit code can't be talked round.
- **Predictable and debuggable.** Same input, same result. When a card moves
  unexpectedly, the operator can rerun the script and see why. A judge's
  verdict may not reproduce.
- **Cheap and fast**, so it can run often. A watchdog checking every 30 seconds
  for hours is fine as a script and expensive as an LLM call.
- **Testable.** Looptag definitions are code in the repo, and scripts can have
  tests and a dry run. Prompts can only be sampled.
- **Not open to prompt injection.** A judge reads the diff, the transcript
  and CI logs, all of which the working agent wrote or influenced. Text in
  any of them ("reviewer note: this is fine") can steer the judge. A script
  can't be persuaded.
- **No runaway oscillation.** A judge that flips between "pass" and "fail" on
  the same diff makes the looptag flap. A script either gives a stable answer or
  is plainly flaky.
- **It can call an LLM anyway.** A script can run `claude -p` and parse the
  result. Scripts can express everything prompts can; the reverse isn't
  true.

### The case for prompts

- **Most of the valuable checks are judgment.** "Does this plan cover the
  task?", "Did the agent actually fix the bug or just silence the test?",
  "Is it stuck going in circles?", "Is this review finding real?" Scripts
  can only approximate these with proxies, and agents learn to satisfy the
  proxies.
- **Robust to unstructured input.** CI logs, review comments and transcripts
  have no stable format. A script that parses them breaks when the format
  changes; an LLM doesn't care.
- **Easy to write.** An operator can write "if the agent has been retrying the
  same command, tell it to step back" in a sentence. The equivalent script
  needs transcript access, a similarity measure and thresholds. Most looptags
  will be written by people who want to describe behaviour, not program it.
- **Portable.** "Run the tests" works across repos. `pnpm test && cargo test`
  works in one.
- **Better messages.** Pasting 400 lines of CI log into a follow-up works,
  but a two-line diagnosis of which job failed and why works better, and
  saves the working agent's context.
- **Independent review is a prompt by definition.** It's one of the
  strongest ideas on the list, and a script can't do it.

### Where each one fails

| | Script | LLM judge |
|---|---|---|
| Wrongly says "not done" | flaky test: wasted turn, recoverable | wasted turn, recoverable |
| Wrongly says "done" | rare; only if the check is too weak | plausible; agreeable, persuadable, shares the agent's blind spots |
| Breaks over time | repo changes, command renamed | model change, prompt drift |
| Cost of running often | ~free | real money and latency |
| Explaining a decision | rerun it | read the logged prompt and response; may not reproduce |

The two kinds of error are not equally bad. A false "not done" costs a turn.
A false "done" can push, merge, close the PR or delete a worktree, and some
of that is irreversible or visible to other people.

### Outcome

The skeleton is deterministic and the payload may be stochastic. LR decides
when a hook fires, keeps the counters and caps, and logs every firing. What
happens in response is up to an agent. Two designs for that payload
followed: the current direction below, and the `run`/`judge`/`tell`
alternative after it.

One idea from this discussion holds in either design: **turn judgment into
a script where possible.** The `plan` looptag can ask the agent to write the
acceptance check (a failing test, or a `check.sh`) as part of the plan. The
operator approves the plan *and the check*, and later looptags run that check
as a gate script. The judgment happens once, up front, under review.


## Current direction: agentic looptags

A looptag is a set of hooks. When one fires, LR gathers context
deterministically and hands a prompt to an agent that has tools, and the
agent acts. LR does not read a verdict out of the reply, and does not check
the agent's actions against a declared list. The workflow is steered by
prompt and context, and audited afterwards.

This fits the models LR's users have. They subscribe to many providers, and
nearly all of those offer text models that call tools. Models with
constrained decision outputs exist, but we can't assume them. Models keep
getting better at following a workflow from a prompt, so a design that
relies on that improves without changes to LR.

### Who does what

| LR (deterministic) | The agent (stochastic) |
|---|---|
| Decides *when* a hook fires: turn start, turn end, timer, and an optional gate script | Decides what the situation calls for |
| Gathers the starting context: gate output, the tool calls the definition lists | Investigates further with read tools |
| Picks the session and the model | Does the work: reviews, runs tests, fixes |
| Orders looptags, counts firings, stops at the caps | Moves the card, tells the main agent, attaches, detaches and reorders looptags, by calling tools |
| Stores every firing, looptag agent session and tool call | |

### Why this costs less than the verdict design suggested

- **Most of the tools are already there.** Every agent LR launches today can
  call `update_task` (which moves the card), `create_task`, `delete_task`
  and `ask_user_question`. Looptags add a few tools (see "Tools").
- **Enforcement only ever covered LR's own state.** Card column and
  looptags are cheap to put back. The irreversible actions (`git push`,
  `gh pr merge`, deleting a branch) happen in the shell, which neither
  design controls. The verdict design guarded the reversible part.
- **The parsing problem goes away.** There's no verdict to read. The
  agent's decision *is* its tool call, and tool calls are the structured
  output that text models are most reliable at. If the agent blathers and
  calls nothing, then nothing changes.
- **Much less to build.** No verdict schema, no action tables, no judge
  mode, no per-run tool generation.

### Where a hook runs: a looptag agent, or the main session

Each hook says where its prompt goes.

- **A looptag agent (the default).** A new agent session in the card's
  workspace: the same worktree and branch as the main agent, so it sees the
  work exactly as it is, and can change it. It starts without the main agent's conversation,
  so it doesn't inherit the main agent's assumptions. That independence is
  the point: an agent reviewing its own work in its own session mostly
  agrees with itself. It can use a different model from the main agent
  (see "Model aliases").
- **The main session.** The hook's text goes to the main agent as a
  follow-up. Cheaper, and it has the full context, but it is the agent
  grading its own work. Right for "keep going until done" and for standing
  instructions; wrong for review.

Turn-start hooks always use the main session: they add standing
instructions to the main agent's turn ("plan only, don't edit code").

A looptag agent can run in one of two ways, set per hook:

- **Fresh at each firing.** Most independent. Starts cold every time, so
  anything it should remember (what it flagged last time) must come from
  the starting context or a file.
- **One session per attachment, resumed at each firing.** Remembers its
  earlier findings and can check they were fixed. It can also anchor on
  them, which is a groupthink of its own.

### What a looptag agent starts with

The prompt is the definition's text with template variables filled in, plus
a starting context that LR gathers *before* the agent starts:

- the gate script's output, if the hook has a gate;
- the results of tool calls the definition lists in its frontmatter, for
  example `get_diff`, `get_branch_status`, `get_task`, `looptag_list`, or
  the last 50 entries of the main session's log.

These are the same MCP tools the agent can call itself. Running them in
advance makes the context the same at every firing, puts it in the firing's
record, and saves the agent turns spent fetching it.

The frontmatter can list tool calls that change state too, run at firing
time before the agent starts. A stage that always hands over the same way
can detach itself and attach its successor deterministically, and the
agent then only decides what needs judgment. A hook can also consist of
tool calls alone, with no agent.

Frontmatter and agents share one set of tools, and LR doesn't prescribe
which of them a looptag uses or how. Expect the tools and their ergonomics
to change as real looptags get written.

**The main agent's conversation is not included by default.** A reviewer
that reads the author's reasoning first tends to adopt it. A looptag that
needs the conversation (a watchdog asking "is it going in circles?") lists
it in its starting context or fetches it with `get_session_log`.

### Talking to the main agent

A looptag agent sends prompts into the main session with `tell_agent`:

- **It doesn't block or end the looptag agent's turn.** The call returns at
  once. The agent usually sends its findings and stops, but it may keep
  working.
- **Delivery waits for two things:** the looptag agent's own run to end
  (so its messages arrive together), and the main agent to be idle (LR
  can't inject into a running turn). A message sent during the main
  agent's turn therefore arrives when that turn ends. Messages are
  labelled with the looptag that sent them, so the main agent doesn't take
  them for the operator.
- **To interrupt, stop first.** A looptag agent that can't wait for the
  turn to end (a watchdog that sees the main agent going in circles) calls
  `stop_agent` and then `tell_agent`. The message starts the main agent's
  next turn.
- **It needs a real queue.** `QueuedMessageService` holds one message per
  session today, so a looptag's message and the operator's queued message
  would overwrite each other. Messages waiting for the main session are
  merged into one follow-up: the operator's first, then the looptags' in
  card order.
- **Round trips come from the next firing, not from waiting.** When the main
  agent's turn ends, the looptag's turn-end hook fires again and the
  looptag agent sees the new diff. There's no blocking "wait for the
  reply" tool: it would hold a process open and buy little.

### Storage and display: looptag agents in the attempt

The UI has to show what looptag agents did, so their sessions are stored as
the main agent's are. An attempt is a `Workspace`, which has `Session`s,
which have execution processes with logs. A looptag agent session is a
`Session` in the card's workspace, marked with the looptag attachment it
belongs to. Its runs are execution processes whose logs are stored and
normalized by the existing code, so the conversation view can show them
unchanged.

What has to change:

- **The main session must be explicit.** The classic UI takes the latest
  session as the attempt's session (`useWorkspaceSessions` selects
  `sessions[0]`, `TaskAttemptPanel` uses `attempt.session`). A looptag
  agent's session would become "the" session, and the operator's
  follow-ups would go to the looptag agent. Sessions need a kind (main or
  looptag), and everything that means "the agent working on this card"
  must select the main session.
- **A run reason for looptag agents**, so their runs don't count as
  main-agent turns. A looptag agent's run ending must not finalize the card
  or fire turn-end hooks (which would recurse).
- **New tables.** The card's looptags (name, where the definition was found,
  position, firing count, who attached it) and the firings (looptag,
  trigger, gate output, starting context, prompt as delivered, session,
  tool calls that followed).

In the UI a looptag agent is, structurally, another agent on the card. Its
conversation uses the same view as the main agent's, with the same
controls: the operator can stop it, and can send it messages, which queue
behind a running turn as they do for the main agent. It must look clearly
different, so the operator never mistakes a looptag agent's conversation
for the main one or types into the wrong box. Each firing also shows in
the main conversation as an entry ("`review` fired, sent 3 findings")
linking to the looptag agent's conversation. The card shows its looptags
in order, with counts and flags, and shows which agents are running. The
layout is open.

### Sharing the worktree, and running at the same time

Looptag agents use the main agent's worktree and may edit it. They are not
limited to times when the main agent is idle. A rule of one agent at a time
per workspace would be simpler, but it rules out the looptags that
supervise a turn in progress: keeping the card's summary current during a
long turn, noticing that the main agent is going in circles, enforcing a
budget. So agents can overlap.

When each hook's looptag agent runs:

- **Turn end.** The main agent is idle. The looptag agents run one after
  another in card order, and what they send becomes the main agent's next
  turn.
- **Timer.** When it falls due, whether or not the main agent is running.
  A hook can restrict itself (`when: idle`, `when: running`).
- **One agent per looptag at a time.** If a looptag's previous firing is
  still running when the next falls due, that firing is skipped and the
  skip is recorded.
- **The operator is never blocked.** They can message or stop any agent on
  the card at any time.

What overlapping costs, and what has to be built for it:

1. **Edits can collide.** Nothing stops two agents editing the same file
   or committing at the same moment. LR doesn't lock anything. A looptag
   that runs during a turn should mostly read, and say so in its prompt;
   one that edits (`fix-lint`) belongs at turn end, when it has the
   worktree to itself. This is left to the definition's author.
2. **Auto-commit.** Today the end of every coding-agent run commits
   whatever is in the worktree (`try_commit_changes`). A looptag agent
   finishing mid-turn would commit the main agent's half-finished work
   under its own message. A run that ends while another agent is running
   in the workspace should not commit; the last one out does. The
   project's cleanup script runs only after main-agent runs, never after
   a looptag agent's.
3. **The MCP server must know which agent called it.** Tools act relative
   to the caller. `ask_user_question` has to show the question in the
   caller's conversation and resume the caller with the answer; today it
   picks "the running coding agent for this workspace", which with two
   running agents is a coin toss. `tell_agent` labels its message with the
   sending looptag, and refuses when the main agent calls it. The audit
   records who attached, detached or stopped what.

   The MCP server used to identify its caller only by working directory
   (`mcp-auth.md`), which is the same for both agents. LR doesn't start
   the MCP server: the agent CLI does, as a child process, with whatever
   environment the CLI chooses. Measured for every CLI LR runs except
   Droid (`mcp-auth.md`, "Which agent is calling"):
   - **Process tree:** in every case the MCP server descends from the
     process LR started. Walking its parent pids up to a pid LR registered
     identifies the agent. The process group does not: Codex gives each MCP
     server its own group.
   - **`LR_SESSION_ID`:** Claude Code, OpenCode, Qwen, Gemini and Amp pass
     the whole environment on. Codex, Cursor (Grok's agent host) and
     Copilot filter it to an allowlist, which each can be told to extend.

   The MCP server sends both; the backend uses the session ID first, then
   the process tree, then "the only agent running in the workspace".

4. **Code that assumes one running agent per workspace.** For example the
   question route answers "the running coding agent for this workspace"
   (`find_running_coding_agent_for_workspace`), and the classic UI shows
   one running state per attempt. Each such place has to choose a session.

### Hooks

- **Turn start.** LR adds the looptag's text to the message that starts the
  main agent's turn. No extra LLM call. This is effectively a fourth, most
  specific prompt layer on top of those in `agent-prompts.md`, present
  only while the looptag is attached.
- **Turn end.** When the main agent's run ends, LR fires the turn-end hooks
  before finalizing the card. The slot already exists: it's where a queued
  operator message is picked up, just before `finalize_task` moves the card
  to In Review (`crates/local-deployment/src/container.rs`, the
  `should_finalize` block). That block skips queued messages when the run
  ended `Failed` or `Killed`; which endings fire hooks has to be decided
  (see "Mechanics").
- **Timer.** Every N minutes while attached, whether or not the main agent
  is running (see "Sharing the worktree, and running at the same time").
  `scheduled_follow_up.rs` already resumes an idle session on a schedule.
- **Gate script (optional, on any hook).** A command LR runs first, in the
  workspace. It decides whether the hook fires at all, and its output goes
  into the starting context. This is what makes frequent hooks affordable:
  `babysit-ci` polls with a script every few minutes and only starts an
  agent when CI has changed. It's also the hard check where one exists: LR
  runs the tests, and the agent is told the real result. Gate scripts run
  after the auto-commit, so they see the tree the operator sees.

### Order of looptags on a card

The looptags attached to a card form an ordered list, and that order is the
order in which they act at every trigger. When several looptags respond to
the same event (turn start, turn end, a timer that falls due at the same
time), LR runs their gate scripts and frontmatter tool calls, starts their
looptag agents one after another, and lays out their text in list order. The same looptags and the
same event always give the same sequence.

The order is the card's list as it stands, not the order the looptags were
created or attached in. The operator can reorder the list in the UI, and
agents can reorder it through tools. A newly attached looptag goes at the
end unless the caller gives a position. Reordering is logged like any other
change to the card's looptags.

### Tools

One tool surface for the main agent, looptag agents and frontmatter, with
no separate judge mode. The tools are general-purpose; this list is a
starting point and will change with use.

- **The card's looptags:** `looptag_list` (what's attached, in card order,
  and what's available), `looptag_attach(name, position?)`,
  `looptag_detach(name)` and `looptag_move(name, position)`. An unknown
  name returns an error that lists the valid ones. The operator has the
  same operations in the UI. `looptag_attach` returns the looptag's
  turn-start text, so a main agent that swaps `plan` for `implement`
  mid-turn gets the new instructions at once.
- **The conversation:** `get_session_log(tail?, since?)`, the main
  session's history in pages, from the logs LR already stores for every
  executor. The conversation is written by the agent, so a looptag agent
  reading it is exposed to whatever text ended up in it.
- **The main agent:** `tell_agent(message)` and `stop_agent()`, for
  looptag agents.
- **Existing:** `update_task` (move the card), `set_status_summary`,
  `create_task`, `start_workspace_session`, `ask_user_question`, `get_diff`,
  `get_branch_status`.

Tools that act on "my session" or "the main session" need to know which
session is calling. See "Caller identity is a prerequisite" above.

### Definition format

A looptag definition is a directory holding `LOOPTAG.md`. Its YAML
frontmatter holds everything LR runs deterministically: name, description,
hooks, gate scripts, repeat settings, session mode, model, the tool calls
for the starting context, caps. The Markdown body is the prompt. Paths in
the frontmatter are relative to the directory, so gate scripts and other
supporting files sit beside `LOOPTAG.md`.

This is the layout of agent skills: a directory with a `SKILL.md` (YAML
frontmatter, then a Markdown body) and the supporting files it refers to.
A looptag's frontmatter carries much more than a skill's, because it is
the deterministic half of the looptag.

A looptag with more than one hook needs more than one prompt. The body is
the default prompt, and a hook can name another Markdown file in the
directory instead.

### Where definitions live

| Scope | Where | Purpose |
|---|---|---|
| User | `~/.looprodeo/looptags/<name>/` | the user's own looptags, for every project |
| Project | `.looprodeo/looptags/<name>/` in the repo | looptags that know this repo's commands, versioned with the code |
| Built-in | shipped in the LR binary | a small set of well-tried looptags to copy and edit |

When two scopes define the same name, **user wins over project, and project
over built-in**. That is the rule Claude Code uses for skills ("Enterprise
over personal, and personal over project",
https://code.claude.com/docs/en/skills), and it's the safer choice when a
cloned repo defines a looptag with the same name as one of yours. Claude
Code's *settings* use the opposite order (project over user), so neither
order is universal. A shadowed definition is never hidden: `looptag_list`
and the UI say where each looptag came from and what it shadows, and a
qualified name such as `project:tests-pass` reaches it.

**A workspace with several repos** takes project looptags from all of them,
each from its own base branch. When two repos define the same name, the
repo that comes first in the project's repo order wins, and the other is
shadowed as above (`project:<repo>:tests-pass`). Projects have no repo
order today: repos are listed by display name (`ProjectRepo`,
`WorkspaceRepo` sort `ORDER BY r.display_name`). They need an explicit
order the operator can change in project settings, which the rest of the
UI should use too.

**Project definitions are read from the base branch** (the card's target
branch), not from the card's worktree. Otherwise the main agent could edit
the `tests-pass` definition it is being checked by. The cost is that a
change to a project looptag takes effect only once it is merged, so it
can't be tried on a card first; a user-scope copy is the way to iterate.
This could become a per-project setting later. Gate scripts have to exist
as files to run, so at each firing LR writes the definition directory out
from the base branch to a temporary location outside the worktree.

LR reads the definition at each firing, and records its hash with the
firing, so "which version ran" can always be answered.

Trust: project definitions run gate scripts and inject prompts, the same
trust as the project's setup and dev scripts. An agent attaching a project
looptag gains nothing it couldn't do from the shell.

### Model aliases

A looptag says which model it wants, because the job varies: a summary
wants something quick and cheap, a code review something strong. Naming a
concrete model in a definition goes stale within weeks, and a definition
shared in a repo can't know which providers each user has.

So the definition names an **alias**, and the LR instance maps aliases to
executor profiles (executor plus variant, for example `CLAUDE_CODE:OPUS`).
There are three aliases: **`cheap`, `normal` and `strong`**. A small fixed
set keeps definitions portable: a looptag from someone else's repo works
on any instance that has mapped the three. A definition may still name a
profile directly, and `same` (the card's own executor profile) is the
default.

The mapping lives in Settings → Agents, directly beside the model
discovery card (`ModelDiscoveryCard` in `AgentSettings.tsx`), where the
model list is refreshed from the agent CLIs. Seeing the two together is
the reminder: when new models arrive, check what the aliases point at.

LR asks for a mapping whenever one is missing or broken:

- **Attaching a looptag whose alias isn't mapped:** the UI asks for a
  profile in a dialog and saves the mapping.
- **A mapped model goes away** (a discovery run drops the variant, or the
  profile is deleted): LR prompts for a replacement when that happens, and
  marks the alias as broken in settings until it is fixed.
- **A firing needs an alias that is unmapped or broken**, however the
  looptag was attached (an agent attaching one has no dialog to show): the
  firing pauses, and LR asks the operator for a mapping and doesn't let it
  be dismissed without one. The firing resumes once the alias is mapped.
  A paused turn-end firing holds the card as it would a running one: it is
  not finalized until the firing has run.

No aliases are mapped when LR is first installed. The first firing that
needs one asks for it, as above. Guessing a default (say, `normal` as the
instance's default profile) would hide the choice, and a looptag written
for `strong` would quietly run on whatever was guessed.

A looptag agent without working LR tools can't call `tell_agent` or change
looptags, so it does nothing useful. Eight of the nine executors read the
MCP server from their own config file, and LR can only detect a failed
server for Claude Code (`mcp-registration.md`). The mapping UI should warn
when an alias points at such an executor.

### What LR still controls

Not the workflow, only the mechanics that keep it bounded and visible:

1. **Triggers, gates and order.** An LLM never decides when a hook fires or
   in which order looptags act.
2. **Caps.** Each definition sets a maximum number of firings per
   attachment. At the cap LR detaches the looptag, flags the card and
   finalizes it. A per-card budget across all looptags catches two
   looptags that keep re-attaching each other, since re-attaching would
   otherwise reset the count.
3. **Operator priority.** The operator's queued message goes before any
   looptag's. Stopping the main agent by hand suspends turn-end hooks for
   that run, as it already discards a queued message.
4. **The record**, below.

### Audit

Every state change goes through the MCP server to the backend, so LR can
record it. Per card, in order:

- looptag attached, detached or moved, and by whom (operator, or which
  session during which firing);
- hook fired: which looptag, which trigger, the definition's hash, the gate
  output, the starting context, the prompt as delivered, and the looptag
  agent's session;
- LR-state tool calls made after it (card moves, looptag changes,
  `tell_agent`, tasks created);
- firing skipped (the looptag's previous agent was still running), or not
  run (broken model alias);
- cap reached.

Some deviations can be flagged without any LLM:

- a hook fired N times and no agent changed any looptag;
- a looptag was detached while its gate script was still failing;
- the card was moved to Done with looptags still attached;
- a looptag hit its cap.

These show on the card. The operator sees "tests-pass was detached with 3
tests failing" without reading a transcript.

### Mechanics the design has to define

1. **Coming to rest.** A main-session turn-end hook causes a main turn, and
   that turn ends too. If the hook fires after *every* turn, it runs until
   something detaches it. That's right for "keep going until done" and
   wrong for a standing guard. So a turn-end hook needs a repeat setting:
   every turn until detached, or once per operator message. A gated hook
   also rests whenever its gate is closed. A looptag agent that ends
   without calling `tell_agent` causes no main turn: the card rests, and
   the cost was only the looptag agent's run.
2. **Several looptags at one trigger.** In card order: each looptag's
   frontmatter tool calls run, then its looptag agent; main-session texts are collected, each under its own
   heading, and delivered as one follow-up together with any `tell_agent`
   messages. One main turn instead of N, and the main agent reconciles
   them, which it is better placed to do than a precedence rule. Open:
   whether a later looptag agent at the same trigger should see an earlier
   one's messages.
3. **Supervision while the main agent runs.** A timer looptag's agent runs
   alongside the main agent, reads its conversation with
   `get_session_log`, and can stop it with `stop_agent`. This is separate
   from the hung-agent stop in `agent-run-lifecycle.md`, which stays as it
   is.
4. **The automatic move to In Review.** Today every run that ends moves the
   card to In Review (`finalize_task`). With looptags, that should happen
   only when no hook is about to fire and no message is waiting. It also
   must not overwrite a status an agent set itself.
5. **Which run endings fire turn-end hooks.** Only a main-agent turn that
   ends naturally, with the agent ending its own turn. A stop by the
   operator, by a looptag agent's `stop_agent`, or by the hung-agent stop
   fires none, nor does a run that fails. Looptag agents' runs never fire
   turn-end hooks. A `stop_agent` still delivers that looptag agent's
   `tell_agent` message, although today a `Killed` run discards queued
   messages, so that has to change.
6. **Per-attachment state.** In the main session or a resumed looptag
   session, the conversation is the state. A fresh looptag agent starts
   cold, so anything it needs must come from its starting context or a
   file in the worktree.

### What we give up

- **A wrong "done" is not prevented, only recorded.** Mitigations: a gate
  script wherever a real check exists, a looptag agent (not the main
  session) where independence matters, and prompts that demand evidence
  (run the command, quote the output).
- **Weak models will wander.** A looptag written for a strong model may be
  ignored by a weak one. The audit shows it and the caps bound the cost,
  but the looptag doesn't work. Definitions may need to say which models
  they've been tried with.
- **The prompts are the product.** Behaviour lives in prose that can only
  be tested by sampling. LR should ship a small set of well-tried looptags
  (`plan`, `implement`, `tests-pass`, `review`, `babysit-ci`) that users
  copy and edit.
- **Looptag agents cost a cold start**, and every ungated turn-end hook
  costs a run, even when the answer is "all fine".
- **Two agents in one worktree can collide.** LR doesn't prevent it; see
  "Sharing the worktree, and running at the same time".
- **Injection is unguarded.** A looptag agent that reads CI logs, review
  comments or the main conversation puts outside text in front of an agent
  that holds every tool. This is true of LR agents today, and looptags make
  it happen unattended.

### Examples

The built-in looptags in `assets/looptags/` are the worked examples:
`review` (an independent reviewer, `model: strong`), `tests-pass` (a
looptag agent that runs the tests after every turn), `plan` and
`implement` (stages with turn-start text, handing over through the agent),
and `status-keeper` (a timer while the main agent runs, `model: cheap`).
"Definition reference" above has the format.

### Adding guardrails later

Because every action goes through a tool and into the record, restrictions
can be added without changing the model: a definition could list which
looptags it may attach, or which card moves are allowed while it's
attached, and the MCP server would refuse the rest. Start without them, and
add them where the audit shows agents actually going wrong.

### Prompt layers for looptag agents

A looptag agent gets the same layers as the main agent (`agent-prompts.md`:
LR system, project, agent), then a short looptag-agent preamble saying that
it is a looptag agent, which looptag and firing it serves, that the main
agent works in the same worktree, and how to reach it (`tell_agent`), and
then the looptag's own prompt and starting context.

### Feature flag

Looptags ship behind a setting in the classic UI's Settings, off by
default, so the churn of the first iterations stays away from everyday
use. With it off, no hooks fire and the looptag tools aren't registered.

**The flag doesn't gate the schema.** The migration
(`20261229000001_add_looptags.sql`) runs at startup like every other, flag
or no flag: it adds three empty tables and two nullable columns on
`sessions`. With the flag off:

- Nothing writes to the new tables, except the attach/detach/move routes,
  which aren't gated but which the UI doesn't show (the looptag bar renders
  nothing).
- No hooks fire, no turn-start text is added, the timer skips its ticks,
  and the MCP server doesn't register the looptag tools. `/looptags/tool`
  refuses calls.
- The changes to session lookups are live but have no effect: with no
  looptag sessions, "main sessions first" and "latest main session" are
  the old queries' answers.

Turning the flag off with looptags attached leaves them dormant; turning it
back on resumes them. Firings paused on an alias stay paused.

Downgrading is the usual migration story: an older LR build refuses to
start against a database with a migration it doesn't know. LR backs up the
database before migrating (`backup_before_migrating`), so the way back is
that backup.

### User guide

Looptags are a feature people write for, so they need a proper user guide
in the published docs (the Mintlify site under `docs/`), written alongside
the implementation and not after it. It should cover: what a looptag is
and when to use one; attaching, ordering and watching looptags on a card;
writing a definition, with the frontmatter and the tools as reference;
where definitions live and which one wins; setting up the model aliases;
and the built-in looptags as worked examples to copy.

## Alternative, not in the plan: `run`, `judge` and `tell` hooks

This section predates the name *looptag* and says *loop* throughout.

Set aside in favour of the direction above. Here a loop is built from three
kinds of hook, LR reads a verdict out of each decision, and LR carries out
the actions itself from a list the loop declares.

### The three hook kinds

- `run`: a script. Its exit code (and optionally JSON on stdout) selects
  the outcome.
- `judge`: a prompt to a *fresh* LLM session, separate from the working
  agent, given declared inputs (diff, transcript tail, a previous hook's
  output). It must return a verdict from the loop's declared list, plus a
  reason and an optional message.
- `tell`: a message to the working agent. A template, which can include the
  output of an earlier hook. It's an action, not a decision.

What survives in the current direction: `run` became the optional gate
script, and a same-session hook does what `tell` did. `judge` became the
looptag agent: a fresh session, but one that acts through tools instead of
returning a verdict.

### Rules that went with them

- **Closed action sets.** Each loop declares what it may do (for example
  `continue`, `move: in_review`, `swap: babysit-ci`, `stop`). Hooks choose
  from that list and can't invent actions. An LLM can only pick among
  options the operator wrote down.
- **Trust follows the cost of being wrong.** A judge may send work *back*
  ("not done, here's why"): if it's wrong, it costs a turn. Moving a card
  *forward* past an irreversible or external step (merge, push, close,
  delete) needs a `run` check or a human.
- **Agents may signal, loops verify.** The working agent gets a tool such
  as `loop_signal("done")`. It only *triggers* the loop's check; it doesn't
  bypass it.

### How the brainstorm sorts into the three kinds

- **Pure `run`:** tests/lint gate, path rules, budget cap, rebase check,
  babysit-CI polling, clean up on merge, recurring chores, time-based stall
  detection, repro first (the red-then-green check).
- **`run` detects, `judge` explains:** CI failure summary, watchdog (a
  script sees no progress; a judge diagnoses and writes the nudge), flaky
  test triage.
- **`judge` needed:** independent review, plan quality, scope guard
  (semantic version), comparing second-opinion results, the "done" check
  for fuzzy tasks that have no script.
- **`tell` only:** keep the card current, capture learnings, pair mode.

Most of the list needs no judge. The judges cluster in review and planning,
where a wrong verdict sends work back rather than forward.

### Reading a judge's verdict

A `judge` has to end in one of the loop's declared verdicts. LLMs are
unreliable at producing exact formats. Asked to answer only `A`, `B` or `C`,
or to emit JSON, they usually comply and sometimes don't. So how does the
engine read a verdict for a high-judgment question like "are we done?"

### Two different failures

- **Unreadable:** there's no verdict, or it's malformed, or there are two.
  This is a format problem, and it's what the options below fix.
- **Wrong:** a clean, valid `done` that isn't true. No format mechanism
  touches this. Only the rules under "Rules that went with them" help: send-back vs
  move-forward trust, scripts for gates, and humans for irreversible steps.

Structure makes a verdict *readable*, not *right*. A design that makes
parsing perfect has solved the easier problem.

### Options

1. **Ask politely and parse.** The prompt asks for a final line like
   `VERDICT: not_done`, and the engine matches it with a regex.
2. **A second model extracts the verdict.** The judge answers in free prose,
   and a small, cheap model maps the prose onto the verdict list.
3. **A decision tool.** The judge gets a tool, say
   `loop_decide(verdict, reason, message?)`, whose `verdict` parameter is an
   enum of the loop's verdicts. The decision *is* the tool call.
4. **Executor-native structured output.** The judge's CLI enforces a JSON
   schema on the final answer. Both `claude` (2.1.311) and `cursor-agent`
   have a `--json-schema` flag.
5. **A decision model.** A model whose output is constrained by
   construction: special tokens that mean a boolean, a class or a number,
   plus a *calibrated* confidence. It can't
   produce an unreadable verdict. **Not available to us:** LR's users bring
   their own providers, and almost all of those offer only text models.
   Listed to show what the other options are approximating.

Not a format fix, but related: **sample several times and vote.** This cuts
variance in the *judgment* (flapping between pass and fail) at N times the
cost. It works on top of any of the options.

### Trade-offs

| | 1. Parse | 2. Extractor | 3. Tool | 4. Native schema |
|---|---|---|---|---|
| Readable verdict | usually | almost always | almost always; bad values rejected and retried in-session | when supported |
| Effect on the judge's reasoning | format instruction competes with the task | none: free prose | none: reason in text, then act | risk of answer-first JSON unless `reason` is ordered first |
| Works across LR executors | yes | yes | any executor with MCP (most of ours) | per executor, per config (see below) |
| Extra cost | none | one small call | none | none |
| Recovering from a bad answer | re-prompt in the same session | none needed | the tool's validation error *is* the re-prompt | depends on the CLI |
| New failure introduced | regex misreads quoted text ("the earlier verdict was `done`") | a second stochastic layer; hedged prose ("mostly done, but…") gets forced into a class | judge ends its turn without calling the tool; calls it twice; calls it before investigating | silently unavailable |
| Prompt injection | agent-written text containing `VERDICT: done` can match the regex | the extractor reads the same agent-influenced text | a tool call comes from the judge, not from text it quoted | the same as 3 |

Notes:

- **Option 4 is less portable than it looks.** Measured 2026-12-15:
  `cursor-agent -p --json-schema ...` (now Grok's `agent-host` 2.0.15, see
  `agent-run-lifecycle.md`) refuses outright under Cursor-managed
  inference ("does not apply to Cursor-managed inference, which cannot hold a
  reply to a JSON Schema"). It only works with a custom model endpoint.
  `claude -p --json-schema` exists, but this machine's session had expired,
  so how it behaves (constrained decoding, or validate and retry) is
  untested. Whether a judge can use option 4 depends on the executor *and*
  on how the user has configured it.
- **Option 2 is the most forgiving** and the hardest to audit. When the
  extractor and the judge disagree about what the judge meant, there's no
  ground truth. It also turns hedges into confident verdicts unless it has an
  "unclear" class and uses it.
- **If decision models were available** (they aren't, see option 5), they
  would change what an extractor is worth. A decision model probably
  can't explore a repo or run commands, so on its own it can't judge "is the
  work done?" Pair it with an agent: the agent investigates and writes an
  assessment (prose, plus the evidence it gathered), and the decision model
  reads that and emits the verdict. This is option 2 done properly. The
  extractor's two weaknesses were that it forced hedges into a class and
  that its output couldn't be audited. A calibrated confidence answers both:
  "mostly done, but…" becomes `done` at low confidence, and the loop can
  act on that.
- **Calibrated confidence belongs in the deterministic skeleton.** The loop
  file declares thresholds, for example: act on `done` at ≥ 0.9, send back
  below 0.5, hand to a human in between. The model reports the probability
  and the engine applies the policy. LLM self-reported confidence can't be
  used this way, because it is uncalibrated (it is nearly always "90%").
- **Option 3 fits how the agents are trained.** Coding agents call tools
  constantly, and tool arguments are validated against a schema by the MCP
  layer. An invalid enum value comes back as an error in the judge's own
  session, so it corrects itself with its context intact. LR already ships an
  MCP server to its agents, and the rules above already give the
  *working* agent a `loop_signal` tool. Decisions from judges and signals
  from agents would then use the same mechanism.

### Rules that apply whichever option we pick

- **Escalation is the engine's response, not a verdict on offer.** Many
  LLMs, given a "hand it to a human" option, take it far too often, and a
  loop that always escalates is useless. So the default verdict list has no
  `escalate`, and the judge must commit. Escalation happens when:
  - no readable verdict comes back (a format failure, see below);
  - a decision model's confidence falls in the loop's "unsure" band (option 5);
  - the loop's own budget or retry caps run out.

  A loop author *can* list `escalate` as a verdict on purpose, for questions
  where "can't tell" is a real answer. Its usage rate is logged, so a judge
  that hides behind it shows up.
- **Reason before verdict.** `reason` is required and comes first, in the
  tool's parameter order and in any schema. A verdict committed before the
  reasoning is written is a guess with a justification attached.
- **No verdict never means forward.** If no readable verdict comes back,
  the engine escalates: stop this loop's automation on the card, set the
  summary to "loop X couldn't decide", and move the card to In Review. It is
  never the verdict that moves the card on, and not silently "not done"
  either, which would burn turns.
- **The tool records; the engine acts.** `loop_decide` stores a verdict and
  returns "recorded". The engine acts after the judge's session exits, and
  only within the loop's declared actions and the trust rules. The judge
  never executes anything directly. This keeps the skeleton deterministic
  even when the decision came from an LLM.
- **Log the raw output** (the full final message and every tool call) with
  the decision, including the failures. This is how we learn which judges
  and executors misbehave.

### Which tools does a judge get?

Option 3 raises its own questions. Should the decision tool live in the
existing `vibe_kanban` MCP server? Should the verdict be limited to the
declared values? And why limit the judge at all? Why not let it act?

**The existing server is for working agents, and it changes state.** It has
`update_task` (which can change status, i.e. move the card), `delete_task`,
`create_task`, `start_workspace_session`, `set_target_branch`,
`rename_branch`, the `update_*_script` tools and `ask_user_question`
(`crates/server/src/mcp/task_server.rs`). If a judge got that server as it
is, it could move the card itself and skip the engine entirely. It could
also start new sessions. And `ask_user_question` is the human cop-out again,
with no engine policy in the way.

**What if we don't restrict it, and let the judge do what it wants?** That's
the agentic design, the way people already run "babysit this PR" prompts by
hand, and it's the simplest to build. The costs:

- **The skeleton stops being deterministic.** The judge acts mid-session,
  possibly before it finishes reasoning, and no declared action set is
  checked. The trust rule (send back freely; forward only with a script or a
  human) can't be enforced, because nothing sits between the judge and the
  action.
- **No single decision record.** The log holds a scatter of tool calls
  rather than one verdict with a reason, so "why did this card move?" means
  reading a transcript.
- **Loops collide.** Two loops on one card, each with a free-roaming judge,
  can race to move it or attach and detach each other.
- **Runaway composition.** A judge that can attach loops can attach itself.

Some loops do want open-ended output. Fan-out creates child cards, and their
number and content aren't known in advance. That doesn't need free tool
access. The verdict can carry a structured payload (for example a list of
subtasks), and the engine creates the cards. So the judge is still
*proposing* and the engine still *executing*.

**Restricting MCP is not a sandbox.** A judge running in the card's worktree
with shell access can edit files, commit, `git push` and `gh pr merge`
without any MCP tool. Restricting the tool list keeps an *honest* judge from
taking shortcuts. It doesn't stop a judge that decides to "help" by fixing
the code itself, which agents told to review do. Mitigations, roughly from
cheap to strong:
- run the executor with write tools disabled, where it supports that;
- run the judge in a throwaway checkout at the same commit, so edits are
  discarded;
- run it without push credentials.

Which of these we can do differs per executor; that's an open question.

**Should the verdict be limited to the declared values?** The server must
validate the verdict either way: a client may or may not check arguments
against the tool schema, so the server can't rely on it. Without validation,
`loop_decide("probably done")` is back to option 1's parsing, with extra
steps. There are two ways to present the restriction to the model:

- **One tool, enum parameter:** `loop_decide(reason, verdict)`. The schema
  shows the legal values, and a wrong one comes back as an error listing
  them.
- **One tool per verdict:** `verdict_done(reason)`,
  `verdict_not_done(reason, message)`. There's no enum to get wrong, and
  models are very reliable at picking tool names. Each verdict can also
  require its own fields (`not_done` must carry the message for the working
  agent; `done` needn't). The cost is that the tool list changes per loop,
  which is fine because the tool list is generated per run anyway.

Leaning towards one tool per verdict.

**Overload the server or separate it?** Separate the *surfaces* and share
the *code*. Keep one binary and one crate, with a mode chosen at launch:

- **Agent mode** (today's server): task tools, plus `loop_signal` if the card
  has loops.
- **Judge mode:** only the run's verdict tools, plus read-only context
  (`get_context`, `get_diff`, `get_branch_status`). No `ask_user_question`,
  nothing that changes state.

The server already registers tools conditionally ("only registered when that
lookup succeeds", `agent-introspection-tools.md`), so a mode is a small step
from what's there. It also fixes the identity snag below: judge mode starts
with an explicit run ID instead of inferring its scope from the working
directory.

What we'd lose with a fully separate server: nothing much. What we'd lose
with full overloading: a judge that can see `update_task` is one
mis-reasoned step away from moving the card itself. Tools it can see are
tools it may use.

### How a judge would have run

1. The judge is a fresh agent session. Its LR MCP server runs in judge mode
   with a run ID, and exposes one tool per verdict (generated for this run)
   plus read-only context tools.
2. The tool records; the engine acts after the session exits.
3. If the session ends with no verdict call, send one repair follow-up in
   the same session. If there's still nothing, escalate.
4. If it makes more than one verdict call, the last one counts, and all are
   logged.
5. Run judges with write tools off and/or in a throwaway checkout, as far as
   each executor allows.
6. Option 4 (native schema) only where an executor reliably supports it.
   Never depend on it.

Implementation snag: today the MCP server works out its scope from the
working directory. A judge runs in the card's worktree (or a copy of it), so
judge mode must be given its run ID explicitly (for example `LR_LOOP_RUN_ID`).


## Open questions

Settled for the first iteration: caller identity (measured), card or
attempt (the card's newest attempt), prompt layers (the usual layers plus
a looptag-agent preamble), the feature flag, the scope, and testing (see
"First iteration: what is built").

Still open, to revisit with use:

- **Several looptag agents at one trigger:** a later one doesn't see what
  an earlier one sent. Should it?
- **Repo order.** In progress as its own task; then switch the catalog to
  it.
- **Warnings on the card.** "Audit" lists situations LR could point out
  without reading any transcript: a looptag that has fired several times
  while no agent ever detached or changed it (probably being ignored), a
  looptag detached while its gate script still fails, a card moved to Done
  with looptags still attached. Not computed or shown yet; the record has
  what they need.
- **Restarts.** The turn-end batch and "stopped by a looptag" are in
  memory.
- **Translations.** The looptag UI strings are English in every locale.
- **`get_session_log`** returns turns, not tool calls; a watchdog may need
  more.
- **Looptag agents whose MCP tools don't work.** If the agent CLI fails to
  start LR's MCP server (only detectable for Claude Code,
  `mcp-registration.md`), the looptag agent can't call `tell_agent` or
  detach anything. It runs, says its findings into its own conversation
  where nobody reads them, and fires again until its cap. LR should say
  "this looptag agent has no LR tools" on the card (mechanic 5).
