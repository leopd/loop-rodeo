#!/bin/bash

SCRIPT="$(readlink -f "$0")"
REPO_ROOT="$(cd "$(dirname "$SCRIPT")/.." && pwd)"
MODE="${1:-release}"

case "$MODE" in
  dev)
    tmux new-session -A -s vk "cd '$REPO_ROOT' && make dev-server; exec bash"
    ;;
  release)
    tmux new-session -A -s vk "cd '$REPO_ROOT' && make release-server; exec bash"
    ;;
  *)
    echo "Usage: $0 [dev|release]  (default: release)"
    exit 1
    ;;
esac
