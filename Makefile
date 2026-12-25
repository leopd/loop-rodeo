# Vibe Kanban Development Makefile

# Configuration
PORT ?= 3333
# Address the server listens on. The API has no authentication (it includes a
# terminal), so the default is loopback only. `:=` rather than `?=` so a HOST
# in the environment (zsh sets one to the machine name) is not picked up by
# accident; override on the command line: `make release-server HOST=0.0.0.0`.
HOST := 127.0.0.1
NVM_DIR_OVERRIDE = $(HOME)/.nvm
NVM_SH = $(NVM_DIR_OVERRIDE)/nvm.sh
DOCKER_IMAGE = vibe-kanban

# Helper to run commands through NVM and pnpm
# We use a subshell to source nvm and then execute the command.
# NVM_DIR is forced to the project-expected location so that a stray
# NVM_DIR in the user's environment (e.g. pointing at /usr/bin) does
# not cause nvm to write into system directories.
RUN_ENV = NVM_DIR=$(NVM_DIR_OVERRIDE) . $(NVM_SH) && nvm use --lts > /dev/null &&

.PHONY: help build-docker build-release check-system-deps clean dev-server install mcp-binary release-server run-docker run-release

# On Linux, verify that the system packages required to build Rust deps
# (openssl-sys, libsqlite3-sys via bindgen) are installed. Fails fast with
# a clear message instead of dying deep in a cargo build.
check-system-deps:
	@if [ "$$(uname -s)" = "Linux" ]; then \
		MISSING=""; \
		command -v pkg-config >/dev/null 2>&1 || MISSING="$$MISSING pkg-config"; \
		pkg-config --exists openssl 2>/dev/null || MISSING="$$MISSING libssl-dev"; \
		command -v clang >/dev/null 2>&1 || MISSING="$$MISSING clang"; \
		ldconfig -p 2>/dev/null | grep -q libclang || MISSING="$$MISSING libclang-dev"; \
		if [ -n "$$MISSING" ]; then \
			echo "ERROR: Missing required system packages:$$MISSING"; \
			echo ""; \
			echo "On Debian/Ubuntu, install with:"; \
			echo "  sudo apt-get update && sudo apt-get install -y build-essential pkg-config libssl-dev clang libclang-dev"; \
			exit 1; \
		fi; \
	fi

help:
	@echo "Available targets:"
	@echo "  build-docker  - Build the production Docker image"
	@echo "  build-release - Build production binaries locally (creates zips in npx-cli/dist)"
	@echo "  clean         - Remove build artifacts and dev assets"
	@echo "  dev-server    - Start the frontend and backend dev servers on PORT=$(PORT)"
	@echo "  install       - Install all dependencies (nvm-based node, pnpm, cargo tools)"
	@echo "  mcp-binary    - Build the MCP server binary (PROFILE=debug|release)"
	@echo "  release-server - Build and run release server on PORT=$(PORT) (smart rebuild)"
	@echo "  run-docker     - Run the production Docker image on PORT=$(PORT)"
	@echo "  run-release    - Run the locally built production binaries"

install: check-system-deps
	@echo "Checking for nvm..."
	@if [ ! -f $(NVM_SH) ]; then \
		echo "Installing nvm..."; \
		curl -o- https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.1/install.sh | bash; \
	fi
	@echo "Installing Node LTS and pnpm..."
	@NVM_DIR=$(NVM_DIR_OVERRIDE) . $(NVM_SH) && nvm install --lts && nvm use --lts && npm install -g pnpm
	@echo "Installing project dependencies..."
	@$(RUN_ENV) pnpm install
	@echo "Installing CLI dependencies..."
	@$(RUN_ENV) cd npx-cli && npm install
	@echo "Checking for Rust..."
	@if ! command -v cargo >/dev/null 2>&1 && [ ! -x "$$HOME/.cargo/bin/cargo" ]; then \
		echo "Installing rustup..."; \
		curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none; \
	fi
	@echo "Installing Rust dev tools..."
	@PATH="$$HOME/.cargo/bin:$$PATH" cargo install cargo-watch sqlx-cli
	@echo "✅ Installation complete."

dev-server:
	@echo "🚀 Starting Vibe Kanban on port $(PORT)..."
	@echo "Frontend: http://localhost:$(PORT)"
	@echo "Backend:  http://localhost:$(shell echo $$(($(PORT) + 1)))"
	@$(MAKE) --no-print-directory mcp-binary PROFILE=debug
	@$(RUN_ENV) PORT=$(PORT) pnpm run dev

release-server: check-system-deps
	@if [ ! -f frontend/dist/index.html ] || \
	    [ -n "$$(find frontend/src frontend/vite.config.ts frontend/package.json shared/types.ts -newer frontend/dist/index.html -print -quit 2>/dev/null)" ]; then \
		echo "Frontend sources changed, rebuilding..."; \
		$(RUN_ENV) cd frontend && pnpm run build; \
	else \
		echo "Frontend dist is up to date, skipping build."; \
	fi
	@echo "Checking release binary..."
	@cargo build --release --bin server
	@$(MAKE) --no-print-directory mcp-binary PROFILE=release
	@echo "🚀 Starting release server on port $(PORT)..."
	@echo "Available at: http://localhost:$(PORT)"
	DISABLE_WORKTREE_CLEANUP=1 HOST=$(HOST) BACKEND_PORT=$(PORT) ./target/release/server

# Build the MCP server binary alongside the main one.
#
# This is not optional for agents to be able to ask questions. VK points each
# agent's MCP config at an MCP binary sitting *next to* the running executable,
# and only falls back to `npx -y vibe-kanban@latest --mcp` when there is no
# sibling. Without this, a local build silently hands agents the *published*
# package, which does not have the `ask_user_question` tool - and the failure
# looks exactly like the agent choosing to ignore it.
#
# PROFILE is debug or release, matching where the server binary lands.
mcp-binary:
	@echo "Checking MCP server binary ($(PROFILE))..."
	@if [ "$(PROFILE)" = "release" ]; then \
		cargo build --release --bin mcp_task_server; \
	else \
		cargo build --bin mcp_task_server; \
	fi

build-docker:
	@echo "🐳 Building Docker image $(DOCKER_IMAGE)..."
	docker build -t $(DOCKER_IMAGE) .

run-docker:
	@echo "🚀 Running Vibe Kanban in Docker on port $(PORT)..."
	@echo "Available at: http://localhost:$(PORT)"
	docker run -p 127.0.0.1:$(PORT):3000 $(DOCKER_IMAGE)

build-release:
	@echo "🏗️  Running local build script..."
	@$(RUN_ENV) bash local-build.sh

run-release:
	@echo "🚀 Running local production build..."
	@if [ ! -d npx-cli/node_modules ]; then \
		echo "Missing CLI dependencies, installing..."; \
		$(RUN_ENV) cd npx-cli && npm install; \
	fi
	@$(RUN_ENV) cd npx-cli && node bin/cli.js

clean:
	@echo "Cleaning up..."
	@rm -rf target
	@rm -rf frontend/dist
	@rm -rf dev_assets
	@rm -f .dev-ports.json
	@echo "✨ Cleaned."
