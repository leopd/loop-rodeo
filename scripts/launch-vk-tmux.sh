#!/bin/bash

MODE="${1:-release}"
case "$MODE" in
  dev)
    tmux new-session -A -s vk "cd adev/vibe-kanban && make dev-server; exec bash"
    ;;
  release)
    tmux new-session -A -s vk "cd adev/vibe-kanban && make release-server; exec bash"
    ;;
  *)
    echo "Usage: $0 [dev|release]  (default: release)"
    exit 1
    ;;
esac
