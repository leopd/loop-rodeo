#!/usr/bin/env bash
# Build what the browser tests run against, then run them.
#
#   pnpm run test:e2e                 # everything
#   pnpm run test:e2e -- -g "merge"   # extra args go to `playwright test`
#   E2E_SKIP_BUILD=1 pnpm run test:e2e   # reuse the last build
#
# The server is a qa-mode build (agents are the QA mock, never real ones),
# copied to target/e2e/server so a later ordinary `cargo build` can't swap a
# real-agent binary in underneath the tests.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ -z "${E2E_SKIP_BUILD:-}" ]]; then
  (cd frontend && pnpm run build)
  cargo build -p server --features qa-mode --bin server
  mkdir -p target/e2e
  cp target/debug/server target/e2e/server
fi

cd e2e
exec npx playwright test "$@"
