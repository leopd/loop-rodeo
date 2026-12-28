#!/usr/bin/env bash
# Screenshot the classic UI as built from another ref and as built from this
# checkout, against the same sandboxed server and data, and write a
# side-by-side report with pixel diffs. For checking styling changes by eye.
#
#   pnpm run test:visual                # compare against where this branch
#                                       # left main (git merge-base HEAD main)
#   pnpm run test:visual -- <ref>       # compare against another ref
#   E2E_SKIP_BUILD=1 pnpm run test:visual   # reuse the qa-mode server build
#
# The base ref is built in a temporary git worktree with its own
# `pnpm install`. See e2e/visual/screens.spec.ts for the scenes.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$(pwd)
BASE=${1:-$(git merge-base HEAD main)}

WORK=$(mktemp -d /var/tmp/lr-visual-XXXXXX)
git worktree add --quiet --detach "$WORK/base" "$BASE"
trap 'git -C "$ROOT" worktree remove --force "$WORK/base"' EXIT

(cd "$WORK/base" && pnpm install --frozen-lockfile --silent)
(cd "$WORK/base/frontend" && pnpm run build)
mv "$WORK/base/frontend/dist" "$WORK/before"
(cd frontend && pnpm run build)
cp -r frontend/dist "$WORK/after"

if [[ -z "${E2E_SKIP_BUILD:-}" ]]; then
  cargo build -p server --features qa-mode --bin server
  mkdir -p target/e2e
  cp target/debug/server target/e2e/server
fi

cd e2e
VISUAL_BUILDS="before=$WORK/before,after=$WORK/after" \
  VISUAL_OUT="$WORK/out" \
  npx playwright test -c playwright.visual.config.ts
node visual/report.mjs "$WORK/out"
echo "Report: $WORK/out/index.html"
