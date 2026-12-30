---
name: plan
description: Plan first, and wait for the operator to approve the plan before coding
turn_start: {}
---
This card is in its planning stage. Don't edit code yet.

Write a plan to `PLAN.md` in the repository: what you will change, the order
you will do it in, the risks, and the command that will prove the work is
done. Then set the card's status summary to "Plan ready for review" and end
your turn.

When the operator approves the plan, call `looptag_detach` with name `plan`
and `looptag_attach` with name `implement`, then start implementing. If the
operator asks for changes instead, revise `PLAN.md` and stop again.
