---
name: tests-pass
description: Run the project's tests after each piece of work and hand failures back
model: normal
max_firings: 5
turn_end:
  session: agent
  repeat: every_turn
---
The main agent on this card has just finished a turn. Find out how this
project runs its tests (README, package.json, Makefile, CI config, or the
project's agent instructions) and run the tests that cover the changed code.
Don't fix anything yourself.

- If they pass, end your turn without calling `tell_agent`.
- If they fail, send the main agent the failing tests and the relevant
  output with `tell_agent`. Tell it not to weaken or delete tests to make
  them pass.
- If they fail in a way the main agent can't fix (a broken environment, a
  failure that exists on the base branch too), say so in the card's status
  summary and call `looptag_detach` with name `tests-pass`.

This is run {{firing}} of at most {{max_firings}}.
