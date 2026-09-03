# DOA — do not extend

Everything in this directory (and in `frontend/src/pages/ui-new/`) belongs to the
**Workspaces beta UI**, which is **deprecated-on-arrival**. We are focusing on the
classic projects + Kanban UI instead.

- Off by default behind the `beta_workspaces` config flag
  (`crates/services/src/services/config/versions/v8.rs`); it stays off.
- No new features here. Don't port classic-UI changes into it — the two UIs being
  out of sync is expected.
- The code is kept, not deleted: removing it is churn we don't want. It just has
  to keep compiling and typechecking.
- If a change elsewhere (hooks, contexts, API clients, `shared/types.ts`) breaks
  something here, do the minimum to stay green and move on.

See the "UI direction" section in the repository root `AGENTS.md` for the full
policy.
