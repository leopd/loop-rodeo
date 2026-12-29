# `review` — DEPRECATED, unmaintained

**Do not add features to this crate, fix its bugs, or write tests for it.**
Do not delete it either; it stays in the workspace and compiling.

`review` is the standalone CLI behind `npx vibe-kanban review <PR URL>`. It
clones a GitHub pull request, optionally bundles a Claude Code session for
context, uploads the archive to BloopAI's hosted service at
`https://api.vibekanban.com`, polls for up to 10 minutes and prints the
story-style summary the service writes. All of the real work happens on that
service, which this fork neither runs nor supports (the same family as
`crates/remote`).

Nothing else in the workspace depends on it. It is unrelated to the in-app code
review (`crates/server/src/routes/sessions/review.rs` and the executors' review
actions), which is maintained.

It is left out of the Rust coverage report (`scripts/coverage.sh`). The
pre-release workflow still builds and ships the binary, and `npx-cli` still
launches it.
