#!/bin/bash
#
# link-dev-to-prod.sh
# ====================
#
# Vibe Kanban uses cfg!(debug_assertions) at compile time to choose between
# separate dev and prod data directories. This means a debug build (cargo build)
# and a release build (cargo build --release) operate on completely different
# databases, configs, worktrees, and session logs -- by default they share
# nothing.
#
# If you have been doing all your work in dev mode and want to run a release
# build (e.g. for faster frontend loading via the bundled Vite build), you'd
# normally start from a blank slate with none of your existing projects or
# workspaces visible.
#
# This script creates symlinks so that the release binary's data paths resolve
# to the SAME physical directories as the dev build. After running it, both
# debug and release binaries read and write the same data.
#
# Paths linked (Linux):
#
#   Release path                       ->  Dev path
#   ────────────────────────────────────────────────────────────────────
#   ~/.local/share/vibe-kanban         ->  <repo>/dev_assets
#       (SQLite DB, config.json, profiles, credentials)
#
#   /var/tmp/vibe-kanban               ->  /var/tmp/vibe-kanban-dev
#       (git worktrees for task workspaces)
#
# NOT linked (see note below):
#   ~/.vibe-kanban/<namespace>/        vs  ~/.vibe-kanban/dev/<namespace>/
#       (ACP session JSONL logs -- conversation history only, not project data)
#
# The cache directory (~/.cache/utils) is the same for both dev and release
# on Linux, so no symlink is needed there.
#
# Usage:
#   bash scripts/link-dev-to-prod.sh          # create symlinks
#   bash scripts/link-dev-to-prod.sh --undo   # remove symlinks
#
# This script is idempotent -- safe to run multiple times.
#

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEV_ASSETS_DIR="${REPO_ROOT}/dev_assets"

RELEASE_DATA_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}/vibe-kanban"
DEV_TEMP_DIR="/var/tmp/vibe-kanban-dev"
RELEASE_TEMP_DIR="/var/tmp/vibe-kanban"

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------

link_dir() {
    local target="$1"   # where the symlink points (must exist)
    local link_path="$2" # the symlink to create

    if [ -L "$link_path" ]; then
        local existing_target
        existing_target="$(readlink -f "$link_path")"
        local canonical_target
        canonical_target="$(readlink -f "$target")"
        if [ "$existing_target" = "$canonical_target" ]; then
            echo "  OK (already linked): $link_path -> $target"
            return 0
        else
            echo "  ERROR: $link_path is a symlink but points to $existing_target, not $target"
            echo "         Remove it manually if you want this script to recreate it."
            return 1
        fi
    fi

    if [ -d "$link_path" ]; then
        if [ -z "$(ls -A "$link_path" 2>/dev/null)" ]; then
            echo "  Removing empty directory: $link_path"
            rmdir "$link_path"
        else
            echo "  ERROR: $link_path is a non-empty directory. This means the release build"
            echo "         has its own data. Back it up or remove it, then re-run this script."
            echo "         Contents:"
            ls -la "$link_path" | head -10 | sed 's/^/           /'
            return 1
        fi
    fi

    if [ -e "$link_path" ]; then
        echo "  ERROR: $link_path exists and is not a directory or symlink. Remove it manually."
        return 1
    fi

    mkdir -p "$(dirname "$link_path")"
    ln -s "$target" "$link_path"
    echo "  LINKED: $link_path -> $target"
}

unlink_dir() {
    local link_path="$1"

    if [ -L "$link_path" ]; then
        rm "$link_path"
        echo "  REMOVED: $link_path"
    elif [ -e "$link_path" ]; then
        echo "  SKIPPED: $link_path exists but is not a symlink (leaving it alone)"
    else
        echo "  SKIPPED: $link_path does not exist"
    fi
}

# ---------------------------------------------------------------------------
# Main
# ---------------------------------------------------------------------------

if [ "${1:-}" = "--undo" ]; then
    echo "Removing dev-to-prod symlinks..."
    echo ""
    echo "Data directory:"
    unlink_dir "$RELEASE_DATA_DIR"
    echo ""
    echo "Worktree temp directory:"
    unlink_dir "$RELEASE_TEMP_DIR"
    echo ""
    echo "Done."
    exit 0
fi

echo "Linking release data paths to dev data paths..."
echo ""

# Sanity check: dev_assets should exist (created on first dev run)
if [ ! -d "$DEV_ASSETS_DIR" ]; then
    echo "WARNING: $DEV_ASSETS_DIR does not exist yet."
    echo "         It will be created on first 'make dev-server' run."
    echo "         Creating it now so the symlink is valid."
    mkdir -p "$DEV_ASSETS_DIR"
fi

# Sanity check: dev temp dir should exist
if [ ! -d "$DEV_TEMP_DIR" ]; then
    echo "NOTE: $DEV_TEMP_DIR does not exist yet (created when first workspace runs)."
    echo "      Creating it now so the symlink is valid."
    mkdir -p "$DEV_TEMP_DIR"
fi

echo "Data directory (DB, config, profiles, credentials):"
link_dir "$DEV_ASSETS_DIR" "$RELEASE_DATA_DIR"

echo ""
echo "Worktree temp directory:"
link_dir "$DEV_TEMP_DIR" "$RELEASE_TEMP_DIR"

echo ""
echo "NOTE: ACP session logs are NOT linked."
echo "  Dev:     ~/.vibe-kanban/dev/<namespace>/"
echo "  Release: ~/.vibe-kanban/<namespace>/"
echo "  These are append-only conversation logs, not project/workspace data."
echo "  They do not affect your projects, tasks, or worktrees."

echo ""
echo "Done. Both debug and release builds will now share the same data."
