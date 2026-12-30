---
name: status-keeper
description: Keep the card's status summary current during long turns
model: cheap
timer:
  every_minutes: 10
  when: running
  session: agent
  tools:
    - get_task
    - get_session_log: {tail: 20}
---
The main agent on this card is in the middle of a long turn. From its recent
conversation in the starting context, write a one- or two-line status
summary for someone scanning the board: where the work stands and anything
it needs from them. Set it with `set_status_summary`, unless the current
summary already says the same thing.

Don't message the main agent, and don't edit any files.
