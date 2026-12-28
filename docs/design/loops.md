---
status: proposed
---

# Design: Loops

Nothing is implemented. The design is still being worked out.

Where the design stands (2026-12-27):

- **Decided:** loops are attached and detached only by the operator and by
  other loops, not by columns. Triggers are deterministic.
- **Current lean:** "agentic loops". A hook delivers a prompt to an agent
  that has tools, and the agent acts. LR audits what happened and does not
  enforce a workflow. See "Current direction: agentic loops".
- **Not in the plan:** three hook kinds (`run`, `judge`, `tell`), with LR
  reading a verdict out of a judge and acting on it. Kept under
  "Alternative, not in the plan", because the reasoning explains what the
  current direction gives up.

## Concept

A *loop* is a named, file-defined piece of orchestration attached to a card.
A card can carry several loops at once. Loops register hooks on the card's
lifecycle and react to them:

- **Triggers:** start of an agent turn, end of an agent turn, periodic
  (while an agent runs, or while the card sits in a column), card enters or
  leaves a column, and perhaps PR/CI events.
- **Actions:** send the agent a follow-up, stop the agent, move the card,
  set the card's status summary, notify the user, attach another loop,
  detach itself, create cards.

Because a loop can detach itself and attach the next one, a chain of loops can
carry a card through its whole lifecycle (plan → implement → PR → CI → merge →
clean up) without the user moving it.

Loops are attached and detached only by the operator and by other loops.
Columns do not attach loops: the fixed column set (Todo, In Progress, In
Review, Done, Cancelled) is too rigid to carry that meaning. User-defined
columns could change this later, but we don't start there.

Definitions live on the filesystem (YAML, or Markdown with frontmatter where
the body is a prompt), so they can be version-controlled with the repo.

Existing pieces a loop runtime would build on: `scheduled_follow_up.rs`
(timed follow-ups), `queued_message.rs`, `pr_monitor.rs` (PR status polling,
already moves cards to Done on merge), the end-of-run detection in
`agent-run-lifecycle.md`, and the MCP tools in `agent-introspection-tools.md`.

## What loops could be used for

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
   loop checks that the new test fails on the target branch and passes on the
   card's branch.
5. **Tests can fail.** Mutate or revert the code under test and confirm the new
   tests go red. This is the CLAUDE.md "check that a test can actually fail"
   rule, enforced by a loop.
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

9. **Plan, then implement.** A `plan` loop tells the agent to produce only a
   plan, then moves the card to In Review as "awaiting plan approval". When the
   user approves (moves it back to In Progress, or replies), `plan` detaches
   and attaches `implement`.
10. **Ship it.** After implementation passes the gates: push, open a PR, then
    swap in a `babysit-ci` loop.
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
    its own `implement` loop. The parent loop periodically checks the
    children and moves the parent on when all of them are Done.

### Recurring and non-code work

23. **Recurring chores.** "Bump dependencies every Monday." On Done, the loop
    moves the card back to Todo after a week and starts it again.
24. **Flaky test hunter.** Periodically run a test suite many times and open a
    card for each flake it finds.
25. **Capture learnings.** On Done, ask the agent to write what it found to
    `docs/design/` before the worktree is deleted.
26. **Pair mode.** After every turn, move to In Review and notify. Never
    auto-continue. Useful as an explicit default for sensitive work.

## Deterministic or stochastic?

The biggest design question: how much of a loop's logic is scripts, and how
much is LLM prompts?

### Where the question actually applies

"Loop logic" covers four separate decisions. Each can go either way:

| Decision | Example | Script | LLM |
|---|---|---|---|
| **When** to fire | "end of turn", "every 5 min while running" | natural | no reason to |
| **Whether** a condition holds | "tests pass", "is the plan any good?" | when it's measurable | when it needs judgment |
| **Which** action to take | continue, stop, move, swap loops | from a fixed table | choose from a list |
| **What** to say to the agent | follow-up message text | template plus pasted output | free text |

Asking "scripts or prompts?" once for a whole loop is the wrong granularity. A
good tests gate is a script check, a fixed action table, and a templated
message, with no LLM call of its own. The working agent it messages is
already the stochastic part.

### The case for scripts

- **The reason loops exist.** Agents announce "done" when they aren't: tests
  not run, half the checklist ignored, a claimed fix that doesn't fix
  anything. A loop that asks an LLM whether the work is done brings the same
  failure back one level up. A test exit code can't be talked round.
- **Predictable and debuggable.** Same input, same result. When a card moves
  unexpectedly, the operator can rerun the script and see why. A judge's
  verdict may not reproduce.
- **Cheap and fast**, so it can run often. A watchdog checking every 30 seconds
  for hours is fine as a script and expensive as an LLM call.
- **Testable.** Loop definitions are code in the repo, and scripts can have
  tests and a dry run. Prompts can only be sampled.
- **Not open to prompt injection.** A judge reads the diff, the transcript
  and CI logs, all of which the working agent wrote or influenced. Text in
  any of them ("reviewer note: this is fine") can steer the judge. A script
  can't be persuaded.
- **No runaway oscillation.** A judge that flips between "pass" and "fail" on
  the same diff makes the loop flap. A script either gives a stable answer or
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
  needs transcript access, a similarity measure and thresholds. Most loops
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
a script where possible.** The `plan` loop can ask the agent to write the
acceptance check (a failing test, or a `check.sh`) as part of the plan. The
operator approves the plan *and the check*, and later loops run that check
as a gate script. The judgment happens once, up front, under review.

## Current direction: agentic loops

A loop is a set of prompts that LR delivers to an agent at fixed moments,
for as long as the loop is attached to the card. The agent has tools that
change the card and its loops, and it uses them as the prompt directs. LR
does not read a verdict out of the reply, and does not check the agent's
actions against a declared list. The workflow is steered by prompt and
context, and audited afterwards.

This fits the models LR's users have. They subscribe to many providers, and
nearly all of those offer text models that call tools. Models with
constrained decision outputs exist (Jev is the well-known example) but we
can't assume them. Models keep getting better at following a workflow from
a prompt, so a design that relies on that improves without changes to LR.

### Who does what

| LR (deterministic) | The agent (stochastic) |
|---|---|
| Decides *when* a hook fires: turn start, turn end, timer, and an optional gate script | Decides what the situation calls for |
| Builds the prompt: the loop's text, template variables, the gate script's output | Does the work: runs tests, reviews, fixes |
| Counts firings and stops at the caps | Moves the card, detaches the loop, attaches the next one, by calling tools |
| Records every firing and every tool call | |

### Why this costs less than the verdict design suggested

- **The tools are already there.** Every agent LR launches today can call
  `update_task` (which moves the card), `create_task`, `delete_task` and
  `ask_user_question`. Loops add `loop_attach` and `loop_detach`. "Let the
  agent do what it wants" is the status quo plus two tools.
- **Enforcement only ever covered LR's own state.** Card column and loop
  tags are cheap to put back. The irreversible actions (`git push`,
  `gh pr merge`, deleting a branch) happen in the shell, which neither
  design controls. The verdict design guarded the reversible part.
- **The parsing problem goes away.** There's no verdict to read. The
  agent's decision *is* its tool call, and tool calls are the structured
  output that text models are most reliable at. If the agent blathers and
  calls nothing, then nothing changes: the loop is still attached and fires
  again, up to its cap. No repair round, no `escalate` option to hide behind.
- **Much less to build.** No verdict schema, no action tables, no judge
  mode, no per-run tool generation.

### Hooks and how each is delivered

- **Turn start.** LR adds the loop's text to the message that starts the
  turn. No extra LLM call. This is standing instruction ("plan only, don't
  edit code"), and effectively a fourth, most specific prompt layer on top
  of those in `agent-prompts.md`, present only while the loop is attached.
- **Turn end.** When the agent's run ends, LR sends the loop's text as a
  follow-up in the same session instead of finalizing the card. The slot
  already exists: it's where a queued operator message is picked up, just
  before `finalize_task` moves the card to In Review
  (`crates/local-deployment/src/container.rs`, the `should_finalize` block).
- **Timer.** Every N minutes while attached. If the agent is idle, LR sends
  a follow-up, which resumes the session. `scheduled_follow_up.rs` already
  does this. If the agent is mid-turn, see "Mechanics" below.
- **Gate script (optional, on any hook).** A command LR runs first. It
  decides whether the hook fires at all, and its output goes into the
  prompt. This is what makes frequent hooks affordable: `babysit-ci` polls
  with a script every few minutes and only wakes the agent when CI has
  changed. It's also the hard check where one exists: LR runs the tests,
  and the agent is told the real result.
- **Same session or new session.** By default a hook talks to the working
  agent, which is cheap and has the full context, but it's the agent
  grading its own work. A hook can ask for a fresh session instead (an
  independent reviewer). That costs a cold start, and the reviewer needs a
  way to hand its findings to the working agent.

### Tools

One tool surface for every agent, with no separate judge mode:

- New: `loop_list` (what's attached, what's available), `loop_attach(name)`,
  `loop_detach(name)`. An unknown name returns an error that lists the
  valid ones.
- Existing: `update_task` (move the card), `set_status_summary`,
  `create_task`, `start_workspace_session`, `ask_user_question`.
- Probably needed: a way to send a follow-up to the card's working session
  (for a reviewer in a new session), and a way to stop a running agent (for
  a watchdog).

`loop_attach` returns the attached loop's turn-start text as its result, so
an agent that swaps `plan` for `implement` mid-turn gets the new
instructions at once.

### What LR still controls

Not the workflow, only the mechanics that keep it bounded and visible:

1. **Triggers and gates.** An LLM never decides when a hook fires.
2. **Caps.** Each loop file sets a maximum number of firings per attachment.
   At the cap LR detaches the loop, flags the card and finalizes it. A
   per-card budget across all loops catches two loops that keep re-attaching
   each other, since re-attaching would otherwise reset the count.
3. **Operator priority.** A queued operator message goes before any hook.
   Stopping the agent by hand suspends turn-end hooks for that run, as it
   already discards a queued message.
4. **The audit log**, below.

### Audit

Every state change goes through the MCP server to the backend, so LR can
log it. Per card, in order:

- loop attached or detached, and by whom (operator, or which session during
  which firing);
- hook fired: which loop, which trigger, the gate script's output, the
  prompt as delivered;
- LR-state tool calls made in the turn that followed (card moves, loop
  changes, tasks created);
- cap reached.

Some deviations can be flagged without any LLM:

- a hook fired N times and the agent called no loop tool;
- a loop was detached while its gate script was still failing;
- the card was moved to Done with loops still attached;
- a loop hit its cap.

These show on the card. The operator sees "tests-pass was detached with 3
tests failing" without reading a transcript.

Attribution needs LR to know which session made an MCP call. Agent
processes already get `VK_SESSION_ID` in their environment
(`container.rs`), but the MCP server identifies its caller by working
directory and doesn't use it. Unverified: that every executor passes its
environment on to the MCP server it spawns.

### Mechanics the design has to define

1. **Coming to rest.** A turn-end hook causes a turn, and that turn ends
   too. If the hook fires after *every* turn, the loop runs until the agent
   detaches it. That's right for "keep going until done" and wrong for a
   standing guard, which should check once after each piece of work and
   stay attached. So a turn-end hook needs a repeat setting: every turn
   until detached, or once per operator message. A gated hook also rests
   whenever its gate is closed. A loop with only turn-start text never
   forces a turn; the card rests as it does today.
2. **Several loops at one trigger.** Send one follow-up, with each loop's
   text under its own heading, in attachment order. One turn instead of N,
   and the agent reconciles them, which it is better placed to do than a
   precedence rule.
3. **Hooks while the agent is running.** LR can't inject a message into a
   running turn; a queued message waits for the turn to end. So a timer
   hook either waits until the agent is idle, or runs in a new session
   alongside the working agent. The second raises questions that aren't
   answered yet: can two agent processes share a worktree safely, and
   should an observer be able to stop the working agent? Watchdog and
   budget loops depend on this.
4. **The automatic move to In Review.** Today every run that ends moves the
   card to In Review (`finalize_task`). With loops, that should happen only
   when no hook is about to fire. It also must not overwrite a status the
   agent set itself during the turn.
5. **Agents without working tools.** Eight of the nine executors read the
   MCP server from their own config file, and LR can only detect a failed
   server for Claude Code (`mcp-registration.md`). An agent without the
   tools can't detach anything. The loop runs to its cap and the audit
   shows "no tool calls". That's acceptable as a failure, but it should be
   reported as "this agent has no LR tools", not left for the operator to
   work out.
6. **Per-attachment state.** In the same session, the conversation is the
   state. A new session starts cold each time, so anything it needs (what
   it flagged last time) must come from the prompt variables, the audit
   log, or a file in the worktree.

### What we give up

- **A wrong "done" is not prevented, only recorded.** A same-session hook
  asks the agent that just said "done" whether it's done. Mitigations: a
  gate script wherever a real check exists, a new-session hook where
  independence matters, and prompts that demand evidence (run the command,
  quote the output).
- **Weak models will wander.** A loop written for a strong model may be
  ignored by a weak one. The audit shows it and the caps bound the cost,
  but the loop doesn't work. Loops may need to say which models they've
  been tried with.
- **The prompts are the product.** Behaviour lives in prose that can only
  be tested by sampling. LR should ship a small set of well-tried loops
  (`plan`, `implement`, `tests-pass`, `review`, `babysit-ci`) that users
  copy and edit.
- **Every ungated turn-end hook costs a turn**, even when the answer is
  "yes, all fine".
- **Injection is unguarded.** A hook that reads CI logs or review comments
  puts outside text in front of an agent that holds every tool. This is
  true of LR agents today, and loops make it happen unattended.

### Sketch of a loop file

Illustrative only; the format is not settled.

```markdown
---
name: tests-pass
description: Keep the test suite green after every piece of work
turn_end:
  gate: ./scripts/run-tests.sh   # fires only when this fails
  repeat: every_turn
max_firings: 5
---
The test suite is failing. Output:

{{gate.output}}

Fix the failures. Don't weaken or delete tests to make them pass.
This is attempt {{firing}} of {{max_firings}}. If you can't fix it, say why
in the status summary and call `loop_detach("tests-pass")`.
```

```markdown
---
name: plan
description: Write a plan and wait for approval before coding
---
Don't edit code yet. Write a plan to `PLAN.md`, including the command that
will prove the work is done. Then set the status summary to "Plan ready for
review" and end your turn.

When the operator approves the plan, call `loop_detach("plan")` and
`loop_attach("implement")`.
```

`tests-pass` is a guard: it stays attached and needs no decision from the
agent. `plan` is a stage: it hands over to the next loop.

### Adding guardrails later

Because every action goes through a tool and into the log, restrictions can
be added without changing the model: a loop file could list which loops it
may attach, or which card moves are allowed while it's attached, and the
MCP server would refuse the rest. Start without them, and add them where
the audit log shows agents actually going wrong.

## Alternative, not in the plan: `run`, `judge` and `tell` hooks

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
script, and every hook now does what `tell` did. `judge` has no equivalent;
the nearest thing is a hook that runs in a new session.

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
   plus a *calibrated* confidence. Jev is the best-known example. It can't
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
judge mode must be given its run ID explicitly (for example `VK_LOOP_RUN_ID`).

## Other open questions

- **Where definitions live.** In the repo (`.vk/loops/*.md`, versioned with
  the code they check), user-global (`~/.config/vibe-kanban/loops/`), or both
  with an override order?
- **Trust.** Repo-defined loops run gate scripts and inject prompts. That is
  the same trust level as the project's existing setup/dev scripts, but it
  should be stated.
- **How the operator attaches and sees loops** on a card in the classic UI,
  and where the audit log and its flags are shown.
- The numbered items under "Mechanics the design has to define".
