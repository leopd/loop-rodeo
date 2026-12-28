<p align="center">
  <picture>
    <source srcset="frontend/public/loop-rodeo-logo-dark.svg" media="(prefers-color-scheme: dark)">
    <source srcset="frontend/public/loop-rodeo-logo.svg" media="(prefers-color-scheme: light)">
    <img src="frontend/public/loop-rodeo-logo.svg" alt="Loop Rodeo Logo">
  </picture>
</p>

<p align="center">A Kanban board for running coding agents — Claude Code, Cursor, Codex, OpenCode, Gemini CLI, Amp and others — in parallel, each in its own git worktree.</p>

![](frontend/public/vibe-kanban-screenshot-overview.png)

> **This is a maintained fork.** Loop Rodeo is a fork of Vibe Kanban,
> created by [BloopAI](https://github.com/BloopAI/vibe-kanban), which is no
> longer developing it. This fork carries the code forward under the original
> Apache 2.0 license. The last upstream changes merged here are from
> February 2026.

## Overview

Each task on the board is worked on by a coding agent in an isolated git
worktree. From the board you can:

- Run several agents at once, and switch between agents and models per task
- Follow each agent's conversation and answer it when it needs you
- Review the diff, rebase, and start a dev server for each task
- Manage agent MCP configuration in one place
- Open projects in your editor over SSH when VK runs on a remote machine

## What's different in this fork

- **A better classic UI.** Development happens in the classic Kanban UI; the
  newer "Workspaces" beta UI is switched off. Additions include collapsible
  conversation turns, "last active" times on turns and cards, scheduled send
  (queue a prompt to go out after a quota reset), drag-to-reorder for projects
  and cards, and fixes for tasks getting stuck "In Progress".
- **Usable on a phone.** In portrait the classic UI shows one thing at a time:
  the board becomes a list with a tab per status, and an open task gets the
  whole screen with a one-row header and a compact message box, so the
  conversation has room even with the keyboard up. Diffs open collapsed, which
  keeps large changes responsive on any screen.
- **Agents help maintain the board.** New MCP tools let an agent ask you
  multiple-choice questions (shown as cards in the conversation), keep its own
  card's status summary current, check and change its branch and target
  branch, and see the same diff you see in the diff panel.
- **Model lists come from the agent CLIs.** Settings → Agents → "Check for new
  models" asks the installed Claude Code, Cursor, Codex and OpenCode CLIs which
  models they offer, shows what changed, and applies it when you confirm — so
  new model releases don't need a code change.
- **More tests, fewer bugs.** We've added a lot of tests (frontend unit
  tests, API tests and browser tests) and fixed a bunch of bugs along the way.
- **Some features removed.** The "Create PR" button, setup/cleanup script
  controls, and Sentry error reporting are gone.

Design notes for the larger changes are in [`docs/design/`](docs/design/).

## Installation

There is no published package for this fork: `npx vibe-kanban` installs
upstream's last release, not this code. Build from source instead.

First, install and log in to the coding agents you want to use (for example
`claude`, `cursor-agent`, `codex`, `opencode`).

### Prerequisites

- [Rust](https://rustup.rs/) (toolchain pinned in `rust-toolchain.toml`)
- [Node.js](https://nodejs.org/) (>=18)
- [pnpm](https://pnpm.io/) (>=8)

On Linux (Debian/Ubuntu), building needs a C toolchain plus OpenSSL and
libclang headers:

```bash
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libssl-dev clang libclang-dev
```

On macOS, the Xcode Command Line Tools (`xcode-select --install`) cover the
same ground.

### Build and run

```bash
make install         # nvm + Node LTS, pnpm, project deps, cargo-watch, sqlx-cli (and rustup if missing)
make release-server  # build and run on http://localhost:3333
```

`make release-server` rebuilds only what changed, and also builds the
`mcp_task_server` binary that agents use to talk to VK. Without that binary
next to the server, agents fall back to the published upstream package, which
lacks this fork's MCP tools. Set the port with `make release-server PORT=4000`.

Note that `release-server` disables automatic worktree cleanup
(`DISABLE_WORKTREE_CLEANUP=1`), and listens on `127.0.0.1` only. The API has
no authentication, and it includes a terminal, so anyone who can reach the port
can run commands as you. To use VK from another machine, prefer an SSH tunnel
(`ssh -L 3333:localhost:3333 <host>`) or `tailscale serve` pointed at
`http://127.0.0.1:3333` over listening on the network. If you do want that,
`make release-server HOST=0.0.0.0`.

Run `make help` for the other targets.

## Documentation

- [`docs/`](docs/) — user documentation (the source of the original
  vibekanban.com docs site; some pages describe upstream features that this
  fork has removed or never used, such as the hosted cloud service)
- [`docs/design/`](docs/design/) — design notes for this fork's changes

The hosted/team features (`crates/remote`, `remote-frontend/`) depended on a
server BloopAI operated. The code is still here but is not supported.

## Support and contributing

Bug reports and pull requests are welcome via GitHub issues and PRs on this
repository. For anything large, open an issue first to discuss it.

Agent-facing repository guidelines (structure, commands, testing rules) are in
[`CLAUDE.md`](CLAUDE.md).

## Development

### Running the dev server

```bash
pnpm i
pnpm run dev       # or: make dev-server
```

This starts the frontend and backend with auto-assigned ports. A blank DB is
copied from the `dev_assets_seed` folder.

### Checks and tests

```bash
pnpm run check          # frontend typecheck
pnpm run backend:check  # cargo check
pnpm run lint
pnpm run test           # Vitest + cargo test --workspace
```

### Building the frontend only

```bash
cd frontend
pnpm build
```

### Environment variables

The following environment variables can be configured at build time or runtime:

| Variable | Type | Default | Description |
|----------|------|---------|-------------|
| `POSTHOG_API_KEY` | Build-time | Empty | PostHog analytics API key (analytics are disabled if empty) |
| `POSTHOG_API_ENDPOINT` | Build-time | Empty | PostHog analytics endpoint (analytics are disabled if empty) |
| `PORT` | Runtime | Auto-assign | **Production**: Server port. **Dev**: Frontend port (backend uses PORT+1) |
| `BACKEND_PORT` | Runtime | `0` (auto-assign) | Backend server port (dev mode only, overrides PORT+1) |
| `FRONTEND_PORT` | Runtime | `3000` | Frontend dev server port (dev mode only, overrides PORT) |
| `HOST` | Runtime | `127.0.0.1` | Address the backend listens on (in dev, the frontend dev server too). The API is unauthenticated, so think twice before `0.0.0.0` |
| `MCP_HOST` | Runtime | Value of `HOST` | MCP server connection host (use `127.0.0.1` when `HOST=0.0.0.0` on Windows) |
| `MCP_PORT` | Runtime | Value of `BACKEND_PORT` | MCP server connection port |
| `DISABLE_WORKTREE_CLEANUP` | Runtime | Not set | Disable all git worktree cleanup including orphan and expired workspace cleanup |
| `VK_ALLOWED_ORIGINS` | Runtime | Not set | Comma-separated list of origins that are allowed to make backend API requests (e.g., `https://vk.example.com`). Their host names are also accepted in the `Host` header; see below |

**Build-time variables** must be set when running `pnpm run build`. **Runtime
variables** are read when the application starts. Analytics are off unless you
build with the PostHog variables set.

### Self-hosting behind a reverse proxy or custom domain

When running Loop Rodeo behind a reverse proxy (e.g., nginx, Caddy, Traefik),
on a custom domain, or over Tailscale, set `VK_ALLOWED_ORIGINS`. Without it,
the browser's Origin header won't match the backend's expected host, and API
requests will be rejected with a 403 Forbidden error.

The backend also checks the `Host` header of every API request, to block
DNS-rebinding attacks from web pages you visit. Without configuration it
accepts IP addresses, `localhost`, this machine's hostname (and
`<hostname>.local`), and `*.ts.net` / `*.trycloudflare.com` tunnel names. If
you reach Loop Rodeo by any other name, for example through a reverse proxy
that forwards the original `Host`, list that name in `VK_ALLOWED_ORIGINS`.
Otherwise API requests fail with a 403 whose body names the rejected host.

```bash
# Single origin
VK_ALLOWED_ORIGINS=https://vk.example.com

# Multiple origins (comma-separated)
VK_ALLOWED_ORIGINS=https://vk.example.com,https://vk-staging.example.com
```

### Remote deployment

When running Loop Rodeo on a remote server, you can configure your editor to
open projects via SSH:

1. **Expose the web UI** with Tailscale, Cloudflare Tunnel, ngrok, or similar.
2. **Configure remote SSH** in Settings → Editor Integration:
   - Set **Remote SSH Host** to your server hostname or IP
   - Set **Remote SSH User** to your SSH username (optional)
3. **Prerequisites**:
   - SSH access from your local machine to the remote server
   - SSH keys configured (passwordless authentication)
   - VSCode Remote-SSH extension

When configured, the "Open in VSCode" buttons generate URLs like
`vscode://vscode-remote/ssh-remote+user@host/path` that open your local editor
and connect to the remote server.

## License

Apache 2.0 — see [`LICENSE`](LICENSE). Originally developed by
[BloopAI](https://github.com/BloopAI/vibe-kanban).
