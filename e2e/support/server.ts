/**
 * A real vibe-kanban server per test, sandboxed.
 *
 * Every directory the server writes to (config + database, worktrees, cache,
 * $HOME) lives in a fresh temp dir. Variables inherited from the shell that
 * would point it somewhere real — BACKEND_PORT (under VK this is the user's
 * live server), HOST, the desktop-notification D-Bus — are overridden.
 *
 * The binary is a `qa-mode` build copied to target/e2e/server by
 * `pnpm run test:e2e`, so its agent is the QA mock and never a real one. As a
 * second guard the server gets a PATH without npx/node, which every real
 * agent needs to start.
 */
import { spawn, execFileSync, type ChildProcess } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
export const REPO_ROOT = path.resolve(HERE, '../..');
export const SERVER_BIN =
  process.env.VK_E2E_SERVER_BIN ?? path.join(REPO_ROOT, 'target/e2e/server');
const CONFIG_TEMPLATE = path.join(REPO_ROOT, 'target/e2e/config.json');

/** On-disk temp space where available (tmpfs hides SQLite commit races). */
function sandboxParent(): string {
  return existsSync('/var/tmp') ? '/var/tmp' : tmpdir();
}

function systemPath(): string {
  // Just enough for git and sh; deliberately nothing from nvm/pnpm/cargo.
  // A directory that holds npx is left out unless git or sh lives there too.
  return ['/usr/local/bin', '/usr/bin', '/bin']
    .filter(
      (d) =>
        !existsSync(path.join(d, 'npx')) ||
        existsSync(path.join(d, 'git')) ||
        existsSync(path.join(d, 'sh'))
    )
    .join(':');
}

function serverEnv(root: string): NodeJS.ProcessEnv {
  const env: NodeJS.ProcessEnv = {};
  for (const key of ['LANG', 'LC_ALL', 'TZ', 'USER', 'LOGNAME']) {
    if (process.env[key]) env[key] = process.env[key];
  }
  return {
    ...env,
    PATH: systemPath(),
    HOME: path.join(root, 'home'),
    XDG_CONFIG_HOME: path.join(root, 'home/.config'),
    XDG_DATA_HOME: path.join(root, 'home/.local/share'),
    VK_ASSET_DIR: path.join(root, 'assets'),
    VK_TEMP_DIR: path.join(root, 'tmp'),
    VK_CACHE_DIR: path.join(root, 'cache'),
    BACKEND_PORT: '0',
    HOST: '127.0.0.1',
    VK_QA_MOCK_LINE_DELAY_SECS: process.env.VK_QA_MOCK_LINE_DELAY_SECS ?? '0',
    RUST_LOG: 'info',
  };
}

function makeSandbox(prefix: string): string {
  const root = mkdtempSync(path.join(sandboxParent(), prefix));
  for (const sub of ['assets', 'tmp', 'cache', 'home', 'repos']) {
    mkdirSync(path.join(root, sub), { recursive: true });
  }
  writeFileSync(
    path.join(root, 'home/.gitconfig'),
    '[user]\n\tname = VK E2E\n\temail = vk-e2e@example.com\n[init]\n\tdefaultBranch = main\n'
  );
  return root;
}

async function launch(
  root: string,
  extraEnv: Record<string, string> = {}
): Promise<{ child: ChildProcess; port: number }> {
  if (!existsSync(SERVER_BIN)) {
    throw new Error(
      `${SERVER_BIN} is missing. Run \`pnpm run test:e2e\` from the repo root, ` +
        'which builds the qa-mode server and the frontend first.'
    );
  }
  const logPath = path.join(root, 'server.log');
  const log = openSync(logPath, 'w');
  const child = spawn(SERVER_BIN, [], {
    cwd: root,
    env: { ...serverEnv(root), ...extraEnv },
    stdio: ['ignore', log, log],
  });
  const started = Date.now();
  for (;;) {
    const text = readFileSync(logPath, 'utf8');
    const m = text.match(/Server running on http:\/\/127\.0\.0\.1:(\d+)/);
    if (m) return { child, port: Number(m[1]) };
    if (child.exitCode !== null) {
      throw new Error(
        `server exited (${child.exitCode}) before listening:\n${text}`
      );
    }
    if (Date.now() - started > 30_000) {
      child.kill('SIGKILL');
      throw new Error(`server did not start within 30s:\n${text}`);
    }
    await new Promise((r) => setTimeout(r, 50));
  }
}

async function stop(child: ChildProcess) {
  if (child.exitCode !== null) return;
  const exited = new Promise((r) => child.once('exit', r));
  child.kill('SIGTERM');
  const timeout = new Promise((r) => setTimeout(r, 5000));
  await Promise.race([exited, timeout]);
  if (child.exitCode === null) child.kill('SIGKILL');
}

/**
 * The config every server starts with: the server's own defaults, with
 * onboarding done and analytics/notifications/sounds off. Written once by the
 * global setup.
 */
export async function writeConfigTemplate() {
  const root = makeSandbox('vk-e2e-template-');
  try {
    const { child } = await launch(root);
    await stop(child);
    const config = JSON.parse(
      readFileSync(path.join(root, 'assets/config.json'), 'utf8')
    );
    config.disclaimer_acknowledged = true;
    config.onboarding_acknowledged = true;
    config.analytics_enabled = false;
    config.notifications.sound_enabled = false;
    config.notifications.push_enabled = false;
    // The task panel's feature showcase would cover the page on first open.
    config.showcases = { seen_features: ['task-panel-onboarding'] };
    mkdirSync(path.dirname(CONFIG_TEMPLATE), { recursive: true });
    writeFileSync(CONFIG_TEMPLATE, JSON.stringify(config, null, 2));
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

export interface Project {
  id: string;
  repoId: string;
  repoPath: string;
}

export class VkServer {
  private constructor(
    readonly root: string,
    readonly url: string,
    private child: ChildProcess
  ) {}

  static async start(extraEnv: Record<string, string> = {}): Promise<VkServer> {
    const root = makeSandbox('vk-e2e-');
    writeFileSync(
      path.join(root, 'assets/config.json'),
      readFileSync(CONFIG_TEMPLATE, 'utf8')
    );
    const { child, port } = await launch(root, extraEnv);
    return new VkServer(root, `http://127.0.0.1:${port}`, child);
  }

  async dispose({ keep = false } = {}) {
    await stop(this.child);
    if (!keep) rmSync(this.root, { recursive: true, force: true });
  }

  log(): string {
    return readFileSync(path.join(this.root, 'server.log'), 'utf8');
  }

  // ---- API ----

  async api<T>(method: string, apiPath: string, body?: unknown): Promise<T> {
    const res = await fetch(`${this.url}/api${apiPath}`, {
      method,
      headers: body ? { 'content-type': 'application/json' } : undefined,
      body: body ? JSON.stringify(body) : undefined,
    });
    const json = (await res.json()) as {
      success: boolean;
      data: T;
      message: string | null;
    };
    if (!json.success) {
      throw new Error(`${method} ${apiPath} -> ${res.status}: ${json.message}`);
    }
    return json.data;
  }

  git(cwd: string, ...args: string[]): string {
    return execFileSync('git', args, {
      cwd,
      env: { PATH: systemPath(), HOME: path.join(this.root, 'home') },
      encoding: 'utf8',
    });
  }

  /**
   * A project with one fresh git repo. Files without a source-code extension
   * are invisible to the QA mock, which otherwise deletes and edits random
   * files; its only change is then a new `qa_created_<uuid>.txt`.
   */
  async createProject(
    name: string,
    files: Record<string, string> = { README: 'hello\n' }
  ): Promise<Project> {
    const repoPath = path.join(this.root, 'repos', name);
    mkdirSync(repoPath, { recursive: true });
    this.git(repoPath, 'init', '-q', '-b', 'main');
    for (const [file, content] of Object.entries(files)) {
      writeFileSync(path.join(repoPath, file), content);
    }
    this.git(repoPath, 'add', '-A');
    this.git(repoPath, 'commit', '-q', '--allow-empty', '-m', 'initial');
    const project = await this.api<{ id: string }>('POST', '/projects', {
      name,
      repositories: [{ display_name: name, git_repo_path: repoPath }],
    });
    const repos = await this.api<{ id: string }[]>(
      'GET',
      `/projects/${project.id}/repositories`
    );
    return { id: project.id, repoId: repos[0].id, repoPath };
  }

  async createTask(projectId: string, title: string): Promise<{ id: string }> {
    return this.api('POST', '/tasks', {
      project_id: projectId,
      title,
      description: null,
      status: null,
      parent_workspace_id: null,
      image_ids: null,
    });
  }

  async startAttempt(
    project: Project,
    taskId: string
  ): Promise<{ id: string; branch: string }> {
    return this.api('POST', '/task-attempts', {
      task_id: taskId,
      executor_profile_id: { executor: 'CLAUDE_CODE', variant: null },
      repos: [{ repo_id: project.repoId, target_branch: 'main' }],
    });
  }

  async sessionId(workspaceId: string): Promise<string> {
    const sessions = await this.api<{ id: string }[]>(
      'GET',
      `/sessions?workspace_id=${workspaceId}`
    );
    return sessions[0].id;
  }

  async followUp(workspaceId: string, prompt: string) {
    const session = await this.sessionId(workspaceId);
    return this.api('POST', `/sessions/${session}/follow-up`, {
      prompt,
      executor_profile_id: { executor: 'CLAUDE_CODE', variant: null },
      retry_process_id: null,
      force_when_dirty: null,
      perform_git_reset: null,
    });
  }

  async waitForIdle(projectId: string, taskId: string, timeoutMs = 30_000) {
    const deadline = Date.now() + timeoutMs;
    for (;;) {
      const tasks = await this.api<
        { id: string; status: string; has_in_progress_attempt: boolean }[]
      >('GET', `/tasks?project_id=${projectId}`);
      const task = tasks.find((t) => t.id === taskId);
      if (task && !task.has_in_progress_attempt && task.status === 'inreview') {
        return task;
      }
      if (Date.now() > deadline) {
        throw new Error(
          `task ${taskId} never went idle: ${JSON.stringify(task)}`
        );
      }
      await new Promise((r) => setTimeout(r, 100));
    }
  }

  async workspace(id: string) {
    return this.api<{ id: string; branch: string; container_ref: string }>(
      'GET',
      `/task-attempts/${id}`
    );
  }
}
