#!/usr/bin/env bash
# Coverage report for the frontend and the Rust workspace. Reported only;
# nothing fails on a low number.
#
#   pnpm run coverage            # both
#   pnpm run coverage -- rust    # just one: rust | frontend
#
# Rust needs cargo-llvm-cov (`cargo install cargo-llvm-cov`). It builds into
# its own target dir, so the first run is a full build. The API tests start
# the server as a child process; llvm-cov collects its profile too, so the
# route handlers count.
set -euo pipefail
cd "$(dirname "$0")/.."
what="${1:-all}"

if [[ "$what" == all || "$what" == frontend ]]; then
  (cd frontend && pnpm run test:coverage)
  echo "Frontend HTML report: frontend/coverage/index.html"
fi

# Dormant client of the deprecated hosted service (crates/remote): inert
# unless LR_SHARED_API_BASE is set, which our builds never do. And the review
# CLI, a client of the same hosted service. See CLAUDE.md.
RUST_IGNORE='services/remote_client\.rs|services/migration/|server/src/routes/(oauth|organizations|migration)\.rs|crates/review/'

if [[ "$what" == all || "$what" == rust ]]; then
  cargo llvm-cov clean --workspace
  cargo llvm-cov --no-report --workspace
  # The agent-run API tests only exist in a qa-mode build.
  cargo llvm-cov --no-report -p server --features qa-mode --test api
  cargo llvm-cov report --ignore-filename-regex "$RUST_IGNORE" --html --output-dir target/coverage
  cargo llvm-cov report --ignore-filename-regex "$RUST_IGNORE" --summary-only \
    | tail -1 | tee target/coverage/summary.txt
  echo "Rust HTML report: target/coverage/html/index.html"
fi
