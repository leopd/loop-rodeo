# Measured: can LR's MCP server tell which agent session started it?

Raw measurements behind "Which agent is calling" in `mcp-auth.md`, kept so
they can be repeated when a pinned agent version changes. Paths under
`/tmp/mcp-probe/` were the scratch directory of the run; the probe and
launcher sources are reproduced under "How to repeat".

Measured 2026-12-29 on Linux (Ubuntu, node v24.18.0, Python 3.14). All probe files are in `/tmp/mcp-probe/`; the raw per-start records are in `/tmp/mcp-probe/probe.log`, one JSON line per probe start.

## Summary

| CLI (as LR launches it) | Version measured | How the probe was registered | `LR_SESSION_ID` reaches the MCP server? | MCP server a descendant of the agent LR spawned? |
| --- | --- | --- | --- | --- |
| Claude Code | `@anthropic-ai/claude-code@2.1.311` (npx) | per-launch `--mcp-config=<json>` + `--strict-mcp-config` (same mechanism LR uses) | **Yes**: the whole environment is passed (measured) | **Yes**: direct child of the `claude` node process (measured) |
| Cursor (`cursor-agent`; on this machine it is Grok Build `agent-host` 2.0.15) | `grok 2.0.15 (public 1.0.106) [unified]` | `~/.cursor/mcp.json` inside a temp HOME (LR's path) | **No by default**: a fixed 8-var allowlist. **Yes** with an explicit `"env": {"LR_SESSION_ID": "${env:LR_SESSION_ID}"}` (or `"${LR_SESSION_ID}"`) in the entry (measured) | **Yes**, but through a per-run daemon that runs in its own session/process group (measured) |
| OpenCode | `opencode-ai@1.18.15` (npx), `serve` mode | `opencode.json` under a temp `XDG_CONFIG_HOME` | **Yes**: whole env (measured) | **Yes**: child of the per-launch `opencode serve` (measured) |
| Qwen Code | `@qwen-code/qwen-code@0.9.1` (npx), `--yolo --acp` | project `.qwen/settings.json` in the cwd | **Yes**: whole env (measured) | **Yes**: child of qwen's relaunched node process (measured) |
| Codex | `@openai/codex@0.180.0` (npx), `app-server` | `config.toml` under a temp `CODEX_HOME`; also per-launch `-c` overrides | **No by default**: a fixed 7-var allowlist. **Yes** with `env_vars = ["LR_SESSION_ID"]`, also as a per-launch `-c 'mcp_servers.<name>.env_vars=["LR_SESSION_ID"]'` (measured) | **Yes**: direct child of the `codex app-server` binary, but **in its own process group** (measured) |
| Gemini CLI | `@google/gemini-cli@0.27.0` (npx), `--experimental-acp` | project `.gemini/settings.json` in the cwd | **Yes**: whole env (measured) | **Yes** (measured) |
| Copilot CLI | `@github/copilot@0.0.403` (npx), `--acp` | `~/.copilot/mcp-config.json` inside a temp HOME (LR's path) | **No by default**: a 7-var allowlist. **Yes** with `"env": {"LR_SESSION_ID": "${LR_SESSION_ID}"}`; `${env:VAR}` is **not** expanded (measured) | **Yes** (measured) |
| Amp | `@sourcegraph/amp@0.0.1764777697-g907e30` (npx), `--execute --stream-json` | `amp.mcpServers` in `~/.config/amp/settings.json` inside a temp HOME | **Yes**: whole env (measured) | **Yes** (measured) |
| Droid | `droid exec` (not npx) | — | **Not measured**: `droid` isn't installed and needs a Factory account | not measured |
| Claude Code Router variant | `@musistudio/claude-code-router@1.0.66 code` | — | not measured (inferred: it runs the same `claude` binary, so same as Claude Code) | not measured |

**Process tree, all CLIs:** in every measured case the MCP server is a descendant of the process LR spawns. No CLI handed the start to a long-lived shared daemon. Grok is the closest: it starts a per-run `agent-host` daemon under `cursor-agent`, and even with a standalone `agent-host run` daemon already listening on its default socket, the `-p` run still started its own (measured). The chain from the MCP server to LR's child is 1–5 hops: npx adds `npm exec` → `sh -c` → `node`, and Qwen and Gemini relaunch themselves once more. So identifying the caller by "same process group" is **unreliable** (Codex and Grok both break it), but walking the **ppid chain** up to a pid LR spawned works in every case measured.

**Env passthrough:** five CLIs pass the whole environment (Claude Code, OpenCode, Qwen, Gemini, Amp). Three filter it to a small fixed allowlist (Grok/cursor-agent, Codex, Copilot), and each of those three has a measured way to let `LR_SESSION_ID` through:

| CLI | Default env of a stdio MCP server (measured) | Way through (measured) |
| --- | --- | --- |
| Grok / `cursor-agent` | `HOME LC_CTYPE LOGNAME NODE_DISABLE_COMPILE_CACHE PATH SHELL TERM USER` | `"env": {"LR_SESSION_ID": "${env:LR_SESSION_ID}"}` or `"${LR_SESSION_ID}"`, both expanded from the agent's env; literals also work |
| Codex 0.180.0 | `HOME LANG LOGNAME PATH SHELL TERM USER` | `env_vars = ["LR_SESSION_ID"]` in config, or per launch `-c 'mcp_servers.<name>.env_vars=["LR_SESSION_ID"]'`; `-c 'mcp_servers.<name>.env={K="v"}'` also works per launch |
| Copilot 0.0.403 | `HOME LC_CTYPE LOGNAME PATH SHELL TERM USER` | `"env": {"LR_SESSION_ID": "${LR_SESSION_ID}"}`; `${env:VAR}` passes through as the literal string; there is also a per-launch `--additional-mcp-config <json>` flag (seen in `--help`, not exercised) |

**Real-world check (measured, no LR contact):** the LR instance running this task is an older build that exports `VK_*` names. Its live `mcp_task_server` (pid 1684645) has `VK_SESSION_ID`, `VK_EXECUTION_ID`, `VK_WORKSPACE_ID` and the rest in `/proc/<pid>/environ`. Its ppid chain is `claude` → `sh -c "claude"` → `npm exec @anthropic-ai/claude-code@2.1.311` → `./target/release/server`. That matches the probe result for Claude Code.

## Per-CLI detail

All chains below are the probe's ppid chain as recorded in `probe.log`. My launch harness (`timeout` → `run.sh` → …) sat where LR's `server` would be, so the chain is cut at the first process LR would have spawned. Above that point every chain continued through my Claude Code session → `./target/release/server` (LR) → `make` → `tmux` → systemd, pid 1. "env count" is the probe's variable count against the launcher's (92 after stripping inherited `VK_*`/`LR_*` and adding `LR_SESSION_ID`, `LR_EXECUTION_ID`, `PROBE_CANARY`).

### Claude Code 2.1.311 (measured)
- Registration: `--strict-mcp-config '--mcp-config={"mcpServers":{"probe":{...}}}'`. The init event reported `{"name":"probe","status":"connected","source":"dynamic"}`.
- Env: probe had `LR_SESSION_ID=probe-claude` and `LR_EXECUTION_ID`. Compared with the launcher it was missing only `_` and `CLAUDE_CODE_CHILD_SESSION`, and gained `CLAUDE_PROJECT_DIR`. So the whole env, minus one Claude-internal variable.
- Chain: `python3 probe.py` → `claude -p …` (node) → `sh -c "claude" …` → `npm exec @anthropic-ai/claude-code@2.1.311 …` (the process LR spawns). Everything is in one process group.
- Note: the nested run then failed with "OAuth session expired and could not be refreshed". This is unrelated, and the MCP server had already been started and connected.

### Cursor `cursor-agent` = Grok Build agent-host 2.0.15 (measured)
- `~/.local/bin/cursor-agent` → `agent-host` → `~/.grok/downloads/agent-host-2.0.15-linux-x86_64` (see also `docs/design/agent-run-lifecycle.md`). Grok reads MCP servers from `~/.grok/config.toml`, `./.grok/config.toml`, `~/.claude.json`, `~/.cursor/mcp.json` and `.mcp.json` (`grok mcp doctor`). It therefore also loads the user's `vibe_kanban` entry from `~/.claude.json`, which is why I ran it in a temp HOME.
- Project-scope servers (`./.grok/config.toml`) are **not started in an untrusted folder** (`mcp doctor`: "folder untrusted (repo-local (project-scoped) server not started…)"). User-scope `~/.cursor/mcp.json`, the file LR writes, is started without any approval step.
- Env: the probe got only 8 vars, without `LR_SESSION_ID`. The per-run node daemon itself **does** have `LR_SESSION_ID` (its `/proc/<pid>/environ` was dumped, names only). So Grok builds the MCP env from an allowlist plus the entry's `env`. With `"env":{"LR_SESSION_ID":"${env:LR_SESSION_ID}","PROBE_EXPLICIT":"literal-value"}` the probe got `LR_SESSION_ID=probe-cursor-env` and the literal. `"${LR_SESSION_ID}"` also worked.
- Chain: `python3 probe.py` → `node …/.grok/runtime/<hash>/node/bin/node …` (agent-host daemon, `grok-agent-host-supervisor …/daemon-<pid>.sock`) → `/bin/sh -c 'socket=$1 … wait "$child" …'` (supervisor shell, **its own session and process group**: pgid=sid=its pid) → `cursor-agent -p --output-format=stream-json --stream-partial-output --force` (the process LR spawns). LR's process-group kill doesn't reach the daemon directly, but the ppid chain is intact.
- Each run started the probe **twice**, about 1 s apart, both from the same daemon.
- With a standalone `cursor-agent agent-host run` daemon already listening on `~/.grok/agent-host/daemon.sock`, a `-p` run still started its own per-run daemon under `cursor-agent`, and the probe was again its descendant. **Not tested:** an interactive Grok "leader" (`~/.grok/leader.sock`, `grok leader list`) running at the same time. Interactive TUI sessions might share one.
- The original Cursor CLI (pre-Grok) isn't installed here, so its behaviour is **not measured**.

### OpenCode 1.18.15 (measured)
- Launched as LR does: `npx -y opencode-ai@1.18.15 serve --hostname 127.0.0.1 --port 0` with `OPENCODE_SERVER_USERNAME/PASSWORD`. MCP servers were started lazily by the first API request for the directory (`GET /mcp?directory=…` returned `{"probe":{"status":"connected"}}`), so no model call was made.
- Env: whole env, plus `AGENT`, `OPENCODE` and `OPENCODE_PID`.
- Chain: `python3 probe.py` → `opencode serve …` → `sh -c "opencode" serve …` → `npm exec opencode-ai@1.18.15 serve …` (LR's child). LR starts one `serve` per execution (`spawn_server_process`, `group_spawn`), so it isn't shared between sessions.

### Qwen Code 0.9.1 (measured)
- Driven by my ACP client like LR's harness (`initialize`, `session/new`), with no prompt. `session/new` returned "Authentication required", but the probe had **already been started at process startup**, in both runs.
- Env: whole env, plus `QWEN_CODE_NO_RELAUNCH`.
- Chain: `python3 probe.py` → `node …/.bin/qwen --yolo --acp` (relaunched child) → `node …/.bin/qwen --yolo --acp` → `sh -c "qwen" …` → `npm exec @qwen-code/qwen-code@0.9.1 …` (LR's child). One process group.
- **Side effect worth knowing about:** Qwen 0.9.1's startup code runs `performInitialAuth` and, if it fails, calls `settings.setValue("User", "security.auth.selectedType", undefined)`. It rewrote `~/.qwen/settings.json` and dropped `selectedType: "openai"`. The user's config targets the newer global qwen 0.30.0, and 0.9.1 could not authenticate with it. I put that one key back (details below). **An LR launch of Qwen on this machine would do the same thing.**

### Codex 0.180.0 (measured)
- Driven like LR's client (`initialize` with clientInfo `vibe-codex-executor`, `initialized`, `thread/start {cwd}`), with no turn. MCP servers started at `thread/start` (`mcpServer/startupStatus/updated` … `ready`). That happened **without auth**: the temp `CODEX_HOME` had no `auth.json`.
- Env: allowlist `HOME LANG LOGNAME PATH SHELL TERM USER`. With `env_vars = ["LR_SESSION_ID"]` the probe also got `LR_SESSION_ID`. Per-launch `codex app-server -c 'mcp_servers.probe_plain.env_vars=["LR_SESSION_ID"]' -c 'mcp_servers.probe_envvars.env={PROBE_EXPLICIT="literal-from-c"}'` worked for both: no config file has to change, which matches the per-launch override suggested in `docs/design/mcp-registration.md`.
- Chain: `python3 probe.py` (**pgid = its own pid**) → `…/codex-linux-x64/…/bin/codex app-server` → `sh -c "codex" app-server` → `npm exec @openai/codex@0.180.0 app-server` (LR's child).
- Documentation: Codex's config reference describes `env_vars` as a list of variables passed through to a stdio MCP server in addition to a default set. I didn't re-read the docs for this note, so the measurement above is the evidence. It agrees with `docs/design/mcp-auth.md`'s "Codex… filtered environment".
- Codex warned that `CODEX_HOME` under `/tmp` prevents helper PATH aliases. This is harmless here.

### Gemini CLI 0.27.0 (measured)
- ACP client as for Qwen. `session/new` returned "Authentication required" (there is no `~/.gemini` login on this machine), but the probe had already been started and discovered ("No prompts, tools, or resources found", as expected for the probe).
- Env: whole env, plus `GEMINI_CLI_NO_RELAUNCH`.
- Chain: `python3 probe.py` → `node …/.bin/gemini --experimental-acp` (relaunched) → `node …/.bin/gemini …` → `sh -c "gemini" …` → `npm exec @google/gemini-cli@0.27.0 …` (LR's child).

### Copilot CLI 0.0.403 (measured)
- ACP client. `session/new` returned "Authentication required", but the probe had already been started.
- Env: 7 vars (`HOME LC_CTYPE LOGNAME PATH SHELL TERM USER`). Through the entry's `env`: `"${LR_SESSION_ID}"` was expanded to `probe-copilot-env`. `"${env:LR_SESSION_ID}"` and a bare `"LR_SESSION_ID"` were passed **as literal strings**. Literals work.
- Chain: `python3 probe.py` → `…/copilot-linux-x64/copilot --allow-all-tools --acp` → `node …/.bin/copilot …` → `sh -c "copilot" …` → `npm exec @github/copilot@0.0.403 …` (LR's child).

### Amp 0.0.1764777697-g907e30 (measured)
- Prompt on stdin with `--execute --stream-json`. With no API key it went into an interactive login flow and waited (killed by `timeout`), but **both probe entries had already been started**.
- Env: whole env, plus `AGENT`, `AGENT_THREAD_ID` and `AMP_CURRENT_THREAD_ID`.
- Chain: `python3 probe.py` → `node --no-warnings …/.bin/amp --execute --stream-json` → `sh -c "amp" …` → `npm exec @sourcegraph/amp@… …` (LR's child).

### Droid (not measured)
`droid` is not installed, LR runs it without npx, and it needs a Factory account.

## How to repeat

### Probe server: `/tmp/mcp-probe/probe.py`

```python
#!/usr/bin/env python3
"""Minimal stdio MCP server that records who started it.

Usage: probe.py <label> [logfile]
Appends one JSON line per start to logfile (default /tmp/mcp-probe/probe.log):
pid, cwd, LR_* env values, env var NAMES (never values except LR_*/a few
harmless ones), and the ppid chain to pid 1 with each cmdline.
Then speaks just enough MCP (initialize, tools/list, ping) and exits when
stdin closes.
"""
import json, os, sys, time

label = sys.argv[1] if len(sys.argv) > 1 else "unlabelled"
logfile = sys.argv[2] if len(sys.argv) > 2 else "/tmp/mcp-probe/probe.log"

def proc_info(pid):
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            cmd = [a.decode(errors="replace") for a in f.read().split(b"\0") if a]
        with open(f"/proc/{pid}/stat") as f:
            stat = f.read()
        # field after the ")" that closes comm: state ppid pgrp session
        rest = stat[stat.rindex(")") + 2:].split()
        ppid, pgrp, sid = int(rest[1]), int(rest[2]), int(rest[3])
        return {"pid": pid, "ppid": ppid, "pgid": pgrp, "sid": sid,
                "cmdline": " ".join(cmd)[:400]}
    except Exception as e:
        return {"pid": pid, "error": repr(e)}

chain, pid = [], os.getpid()
while pid and pid > 0:
    info = proc_info(pid)
    chain.append(info)
    if pid == 1 or "ppid" not in info:
        break
    pid = info["ppid"]

SHOW = {"HOME", "XDG_CONFIG_HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "PROBE_EXPLICIT"}
env = dict(os.environ)
record = {
    "label": label,
    "time": time.strftime("%H:%M:%S"),
    "pid": os.getpid(),
    "cwd": os.getcwd(),
    "LR_vars": {k: v for k, v in env.items() if k.startswith("LR_")},
    "shown_vars": {k: v for k, v in env.items() if k in SHOW},
    "env_count": len(env),
    "env_names": sorted(env),
    "chain": chain,
}
with open(logfile, "a") as f:
    f.write(json.dumps(record) + "\n")

def send(msg):
    sys.stdout.write(json.dumps(msg) + "\n")
    sys.stdout.flush()

for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        msg = json.loads(line)
    except Exception:
        continue
    mid, method = msg.get("id"), msg.get("method")
    if mid is None:
        continue  # notification
    if method == "initialize":
        pv = (msg.get("params") or {}).get("protocolVersion", "2025-06-18")
        send({"jsonrpc": "2.0", "id": mid, "result": {
            "protocolVersion": pv,
            "capabilities": {"tools": {"listChanged": False}},
            "serverInfo": {"name": "lr-probe", "version": "0.0.1"}}})
    elif method == "tools/list":
        send({"jsonrpc": "2.0", "id": mid, "result": {"tools": []}})
    elif method in ("ping",):
        send({"jsonrpc": "2.0", "id": mid, "result": {}})
    elif method in ("resources/list",):
        send({"jsonrpc": "2.0", "id": mid, "result": {"resources": []}})
    elif method in ("prompts/list",):
        send({"jsonrpc": "2.0", "id": mid, "result": {"prompts": []}})
    elif method in ("resources/templates/list",):
        send({"jsonrpc": "2.0", "id": mid, "result": {"resourceTemplates": []}})
    else:
        send({"jsonrpc": "2.0", "id": mid,
              "error": {"code": -32601, "message": f"method not found: {method}"}})
```

### Launcher: `/tmp/mcp-probe/run.sh`

This strips inherited `VK_*` and `LR_*` variables, which matters when you run it from inside an LR agent, sets the probe variables, records the launcher's env var names, and execs the agent in `/tmp/mcp-probe/work`.

```bash
#!/bin/bash
# Usage: run.sh <label> <cmd...>
label=$1; shift
unset $(env | grep -o '^\(VK\|LR\)_[A-Za-z0-9_]*')
export LR_SESSION_ID=probe-$label LR_EXECUTION_ID=probe-exec-$label PROBE_CANARY=1
env | cut -d= -f1 | sort > /tmp/mcp-probe/launcher-env-$label.txt
cd /tmp/mcp-probe/work
echo "launcher pid $$ (exec'd into agent)" >&2
exec "$@"
```

### Protocol drivers
Both drivers make no model call. They start the agent in a new session and kill the whole group at the end.
- `/tmp/mcp-probe/acp_client.py <wait> <cmd…>` (ACP: Qwen, Gemini, Copilot) sends `initialize {"protocolVersion":1,"clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false}}`, then `session/new {"cwd":<cwd>,"mcpServers":[]}`, then sleeps `<wait>` seconds.
- `/tmp/mcp-probe/codex_client.py <wait> <cmd…>` (Codex app-server) sends `initialize {"clientInfo":{"name":"vibe-codex-executor","version":"probe"}}`, the `initialized` notification, then `thread/start {"cwd":<cwd>}`, then sleeps.

Helpers: `show.py <log> <label-prefix>` prints records with their chains. `envdiff.py <label>` diffs the probe's env names against the launcher's. `envnames.sh <out> <regex>` dumps the env var names of a running process.

### Commands (run from `/tmp/mcp-probe`)

```bash
# Claude Code: per-launch, as LR does
timeout 180 ./run.sh claude npx -y @anthropic-ai/claude-code@2.1.311 -p --no-session-persistence \
  --strict-mcp-config '--mcp-config={"mcpServers":{"probe":{"command":"python3","args":["-I","/tmp/mcp-probe/probe.py","claude"]}}}' \
  --output-format=stream-json --verbose "reply with the word ok" </dev/null

# Cursor / Grok: temp HOME holding copies of ~/.grok/{config.toml,auth.json,agent_id};
# probe in $HOME/.cursor/mcp.json (LR's path)
#   {"mcpServers":{"probe":{"command":"python3","args":["-I","/tmp/mcp-probe/probe.py","cursor"]}}}
#   env test entry: ..."env":{"LR_SESSION_ID":"${env:LR_SESSION_ID}","PROBE_EXPLICIT":"literal-value"}
echo "reply with the word ok" | HOME=/tmp/mcp-probe/home-grok timeout 150 ./run.sh cursor \
  /home/leo/.local/bin/cursor-agent -p --output-format=stream-json --stream-partial-output --force
# daemon variant: first start (from work/)
#   HOME=/tmp/mcp-probe/home-grok setsid timeout 120 cursor-agent agent-host run &
# then repeat the -p run

# OpenCode: temp XDG_CONFIG_HOME; xdg-oc/opencode/opencode.json =
#   {"mcp":{"probe":{"type":"local","command":["python3","-I","/tmp/mcp-probe/probe.py","opencode"],"enabled":true}}}
XDG_CONFIG_HOME=/tmp/mcp-probe/xdg-oc OPENCODE_SERVER_USERNAME=opencode OPENCODE_SERVER_PASSWORD=probepw \
  timeout 120 ./run.sh opencode npx -y opencode-ai@1.18.15 serve --hostname 127.0.0.1 --port 0 > oc.out 2>&1 &
curl -s -u opencode:probepw "http://127.0.0.1:<port from oc.out>/mcp?directory=/tmp/mcp-probe/work"

# Qwen: work/.qwen/settings.json = {"mcpServers":{"probe":{"command":"python3","args":["-I","/tmp/mcp-probe/probe.py","qwen"]}}}
# WARNING: Qwen 0.9.1 clears security.auth.selectedType in ~/.qwen/settings.json if its startup
# auth fails. Back that file up first, or use a temp HOME.
timeout 200 ./run.sh qwen python3 -I acp_client.py 8 npx -y @qwen-code/qwen-code@0.9.1 --yolo --acp </dev/null

# Gemini: work/.gemini/settings.json (same shape as Qwen). Creates ~/.gemini if absent; use a temp HOME.
timeout 300 ./run.sh gemini python3 -I acp_client.py 10 npx -y @google/gemini-cli@0.27.0 --experimental-acp </dev/null

# Codex: temp CODEX_HOME/config.toml with [mcp_servers.probe_plain] and
#   [mcp_servers.probe_envvars] env_vars = ["LR_SESSION_ID"]
CODEX_HOME=/tmp/mcp-probe/codex-home timeout 300 ./run.sh codex python3 -I codex_client.py 8 \
  npx -y @openai/codex@0.180.0 app-server </dev/null
CODEX_HOME=/tmp/mcp-probe/codex-home timeout 300 ./run.sh codex-c python3 -I codex_client.py 6 \
  npx -y @openai/codex@0.180.0 app-server -c 'mcp_servers.probe_plain.env_vars=["LR_SESSION_ID"]' \
  -c 'mcp_servers.probe_envvars.env={PROBE_EXPLICIT="literal-from-c"}' </dev/null

# Copilot: temp HOME; $HOME/.copilot/mcp-config.json with "type":"local","tools":["*"] entries
#   (env tests: "${LR_SESSION_ID}", "${env:LR_SESSION_ID}", "LR_SESSION_ID")
HOME=/tmp/mcp-probe/home-copilot npm_config_cache=/home/leo/.npm timeout 300 ./run.sh copilot \
  python3 -I acp_client.py 10 npx -y @github/copilot@0.0.403 --allow-all-tools --acp </dev/null

# Amp: temp HOME; $HOME/.config/amp/settings.json = {"amp.mcpServers":{"probe":{...}}}
echo "reply with the word ok" | HOME=/tmp/mcp-probe/home-amp npm_config_cache=/home/leo/.npm \
  timeout 200 ./run.sh amp npx -y @sourcegraph/amp@0.0.1764777697-g907e30 --execute --stream-json

# Results
python3 -I show.py probe.log <label-prefix>; python3 -I envdiff.py <label>
```

## What this means for the design (inferred, not measured)
- **`LR_SESSION_ID` from env works today** for Claude Code, OpenCode, Qwen, Gemini and Amp, with no change.
- **For Codex,** LR can pass `-c 'mcp_servers.vibe_kanban.env_vars=["LR_SESSION_ID","LR_EXECUTION_ID","LR_WORKSPACE_ID"]'` on each launch, with no config file write.
- **For Cursor/Grok and Copilot,** LR's existing config entry needs an `env` block. For Grok, `${env:VAR}` and `${VAR}` both expand. For Copilot only `${VAR}` expands. A single `"${LR_SESSION_ID}"` spelling works for both. `register_lr_server` currently refreshes only `command`/`args` and treats `env` as the user's, so this would change that rule. For Copilot, a per-launch `--additional-mcp-config` is another option; it was not tested.
- **The ppid-chain fallback works for every CLI measured:** walk up from the MCP server's ppid until a pid that LR spawned. Don't rely on the process group or session: Codex gives each MCP server its own group, and Grok runs it in a separate session.
- **Not measured:** the real (pre-Grok) Cursor CLI, an interactive Grok leader shared across sessions, Droid, and the Claude Code Router variant.
