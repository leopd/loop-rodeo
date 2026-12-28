import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Session, Workspace } from 'shared/types';
import { BaseCodingAgent, EditorType, ScratchType } from 'shared/types';

import {
  ApiError,
  agentsApi,
  approvalsApi,
  attemptsApi,
  configApi,
  executionProcessesApi,
  fileSystemApi,
  handleApiResponse,
  imagesApi,
  mcpServersApi,
  profilesApi,
  projectsApi,
  queueApi,
  repoApi,
  scheduleApi,
  scratchApi,
  searchApi,
  serverTimeApi,
  sessionsApi,
  tagsApi,
  tasksApi,
} from './api';

// The request plumbing every endpoint shares (headers, the `ApiResponse`
// envelope, how failures surface), then the URL / verb / body contract with
// the Rust router, which only shows up at runtime when it is wrong.

const fetchMock = vi.fn();

function jsonResponse(body: unknown, init: ResponseInit = {}) {
  return new Response(JSON.stringify(body), {
    status: 200,
    headers: { 'Content-Type': 'application/json' },
    ...init,
  });
}

/** The error a promise rejects with; fails the test if it resolves. */
async function rejection(promise: Promise<unknown>): Promise<ApiError> {
  try {
    await promise;
  } catch (e) {
    return e as ApiError;
  }
  throw new Error('expected the promise to reject');
}

const ok = (data: unknown = null) => jsonResponse({ success: true, data });

/** The single request made so far: its URL, init and parsed JSON body. */
function lastCall() {
  expect(fetchMock).toHaveBeenCalledTimes(1);
  const [url, init = {}] = fetchMock.mock.calls[0] as [string, RequestInit?];
  const body =
    typeof init.body === 'string' ? JSON.parse(init.body) : init.body;
  return { url, init, body, headers: new Headers(init.headers) };
}

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  // Every failure path logs; keep the output clean.
  vi.spyOn(console, 'error').mockImplementation(() => {});
});

afterEach(() => {
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

describe('request headers', () => {
  it('sends JSON by default', async () => {
    fetchMock.mockResolvedValue(ok());
    await tasksApi.getById('t1');
    expect(lastCall().headers.get('Content-Type')).toBe('application/json');
  });

  it('keeps a Content-Type the caller set, and passes other options on', async () => {
    fetchMock.mockResolvedValue(ok('saved'));
    await expect(profilesApi.save('{"a":1}')).resolves.toBe('saved');
    const { init, headers } = lastCall();
    expect(init.method).toBe('PUT');
    // The raw string is sent as is, not JSON-encoded again.
    expect(init.body).toBe('{"a":1}');
    expect(headers.get('Content-Type')).toBe('application/json');
  });

  it('passes an abort signal through', async () => {
    fetchMock.mockResolvedValue(ok('approved'));
    const controller = new AbortController();
    await approvalsApi.respond(
      'ap1',
      { execution_process_id: 'p1', status: { status: 'approved' } },
      controller.signal
    );
    const { url, init, body } = lastCall();
    expect(url).toBe('/api/approvals/ap1/respond');
    expect(init.signal).toBe(controller.signal);
    expect(body).toEqual({
      execution_process_id: 'p1',
      status: { status: 'approved' },
    });
  });
});

describe('handleApiResponse', () => {
  it('unwraps `data` from a successful envelope', async () => {
    const res = jsonResponse({ success: true, data: { id: 'x' } });
    await expect(handleApiResponse(res)).resolves.toEqual({ id: 'x' });
  });

  it('resolves undefined for 204 No Content without reading a body', async () => {
    const res = new Response(null, { status: 204 });
    await expect(handleApiResponse(res)).resolves.toBeUndefined();
  });

  it('throws the server message for a non-2xx response', async () => {
    const res = jsonResponse(
      { success: false, message: 'Task not found' },
      { status: 404 }
    );
    const err = await rejection(handleApiResponse(res));
    expect(err).toBeInstanceOf(ApiError);
    expect(err.message).toBe('Task not found');
    expect(err.status).toBe(404);
    expect(err.statusCode).toBe(404);
    expect(err.response).toBe(res);
    expect(err.error_data).toBeUndefined();
  });

  it('falls back to the status text when the error body is not JSON', async () => {
    const res = new Response('<html>Bad Gateway</html>', {
      status: 502,
      statusText: 'Bad Gateway',
    });
    await expect(handleApiResponse(res)).rejects.toMatchObject({
      message: 'Bad Gateway',
      status: 502,
    });
  });

  it('falls back to the status code when there is nothing better', async () => {
    const noMessage = jsonResponse({ success: false }, { status: 500 });
    await expect(handleApiResponse(noMessage)).rejects.toThrow(
      'Request failed with status 500'
    );

    const noText = new Response('oops', { status: 503, statusText: '' });
    await expect(handleApiResponse(noText)).rejects.toThrow(
      'Request failed with status 503'
    );
  });

  it('surfaces structured error data from a `success: false` envelope', async () => {
    const res = jsonResponse({
      success: false,
      message: 'Conflicts',
      error_data: { type: 'merge_conflicts', message: 'x' },
    });
    const err = await rejection(handleApiResponse(res));
    expect(err).toBeInstanceOf(ApiError);
    expect(err.message).toBe('Conflicts');
    expect(err.status).toBe(200);
    expect(err.error_data).toEqual({ type: 'merge_conflicts', message: 'x' });
  });

  it('uses a generic message for a bare `success: false`', async () => {
    const withData = jsonResponse({ success: false, error_data: { k: 1 } });
    await expect(handleApiResponse(withData)).rejects.toMatchObject({
      message: 'API request failed',
      error_data: { k: 1 },
    });

    const bare = jsonResponse({ success: false, message: 'Nope' });
    const err = await rejection(handleApiResponse(bare));
    expect(err.message).toBe('Nope');
    expect(err.error_data).toBeUndefined();

    const empty = jsonResponse({ success: false });
    await expect(handleApiResponse(empty)).rejects.toThrow(
      'API request failed'
    );
  });
});

describe('endpoints that return a Result instead of throwing', () => {
  // `push` stands in for all of them (forcePush, rebase, createPR, the
  // run-script endpoints, listOpenPrs, createFromPr): they share the handler.
  const push = () => attemptsApi.push('a1', { repo_id: 'r1' });

  it('returns success with the data', async () => {
    fetchMock.mockResolvedValue(ok('https://github.com/pr/1'));
    await expect(
      attemptsApi.createPR('a1', {
        title: 't',
        body: null,
        target_branch: null,
        draft: null,
        repo_id: 'r1',
        auto_generate_description: false,
      })
    ).resolves.toEqual({ success: true, data: 'https://github.com/pr/1' });
    expect(lastCall().url).toBe('/api/task-attempts/a1/pr');
  });

  it('returns the typed error data of a `success: false` envelope', async () => {
    fetchMock.mockResolvedValue(
      jsonResponse({
        success: false,
        message: 'Force push required',
        error_data: { type: 'force_push_required' },
      })
    );
    await expect(push()).resolves.toEqual({
      success: false,
      error: { type: 'force_push_required' },
      message: 'Force push required',
    });
  });

  it('leaves error and message undefined when the envelope has neither', async () => {
    fetchMock.mockResolvedValue(jsonResponse({ success: false }));
    await expect(push()).resolves.toEqual({
      success: false,
      error: undefined,
      message: undefined,
    });
  });

  it('turns an HTTP error into a failed Result with the best message', async () => {
    fetchMock.mockResolvedValueOnce(
      jsonResponse({ message: 'No remote' }, { status: 400 })
    );
    await expect(push()).resolves.toEqual({
      success: false,
      error: undefined,
      message: 'No remote',
    });

    fetchMock.mockReset();
    fetchMock.mockResolvedValueOnce(
      new Response('gateway', { status: 502, statusText: 'Bad Gateway' })
    );
    await expect(push()).resolves.toMatchObject({ message: 'Bad Gateway' });

    fetchMock.mockReset();
    fetchMock.mockResolvedValueOnce(jsonResponse({}, { status: 500 }));
    await expect(push()).resolves.toMatchObject({
      message: 'Request failed with status 500',
    });
  });
});

describe('query strings', () => {
  beforeEach(() => {
    fetchMock.mockImplementation(async () => ok([]));
  });

  it.each([
    [
      'projectsApi.searchFiles with a mode',
      () => projectsApi.searchFiles('p1', 'a b&c', 'settings'),
      '/api/projects/p1/search?q=a%20b%26c&mode=settings',
    ],
    [
      'projectsApi.searchFiles without a mode',
      () => projectsApi.searchFiles('p1', 'x'),
      '/api/projects/p1/search?q=x',
    ],
    [
      'repoApi.searchFiles',
      () => repoApi.searchFiles('r1', '#1?', 'taskform'),
      '/api/repos/r1/search?q=%231%3F&mode=taskform',
    ],
    [
      'searchApi.searchFiles joins repo ids',
      () => searchApi.searchFiles(['r1', 'r2'], 'q', 'settings'),
      '/api/search?q=q&repo_ids=r1%2Cr2&mode=settings',
    ],
    [
      'attemptsApi.searchFiles',
      () => attemptsApi.searchFiles('a1', 'src/x y'),
      '/api/task-attempts/a1/file-search?q=src%2Fx%20y',
    ],
    [
      'attemptsApi.getPrComments',
      () => attemptsApi.getPrComments('a1', 'r/1'),
      '/api/task-attempts/a1/pr/comments?repo_id=r%2F1',
    ],
    [
      'fileSystemApi.list with a path',
      () => fileSystemApi.list('/home/me/my repo'),
      '/api/filesystem/directory?path=%2Fhome%2Fme%2Fmy%20repo',
    ],
    [
      'fileSystemApi.list without one',
      () => fileSystemApi.list(),
      '/api/filesystem/directory',
    ],
    [
      'fileSystemApi.listGitRepos with a path',
      () => fileSystemApi.listGitRepos('/a&b'),
      '/api/filesystem/git-repos?path=%2Fa%26b',
    ],
    [
      'fileSystemApi.listGitRepos without one',
      () => fileSystemApi.listGitRepos(),
      '/api/filesystem/git-repos',
    ],
    [
      'tagsApi.list with a search',
      () => tagsApi.list({ search: 'bug fix' }),
      '/api/tags?search=bug%20fix',
    ],
    ['tagsApi.list without one', () => tagsApi.list(), '/api/tags'],
    [
      'repoApi.listOpenPrs with a remote',
      () => repoApi.listOpenPrs('r1', 'up stream'),
      '/api/repos/r1/prs?remote=up%20stream',
    ],
    [
      'repoApi.listOpenPrs without one',
      () => repoApi.listOpenPrs('r1'),
      '/api/repos/r1/prs',
    ],
    [
      'configApi.checkEditorAvailability',
      () => configApi.checkEditorAvailability(EditorType.VS_CODE),
      '/api/editors/check-availability?editor_type=VS_CODE',
    ],
    [
      'configApi.checkAgentAvailability',
      () => configApi.checkAgentAvailability(BaseCodingAgent.CLAUDE_CODE),
      '/api/agents/check-availability?executor=CLAUDE_CODE',
    ],
    [
      'mcpServersApi.load',
      () => mcpServersApi.load({ executor: BaseCodingAgent.CLAUDE_CODE }),
      '/api/mcp-config?executor=CLAUDE_CODE',
    ],
  ])('%s', async (_name, call, url) => {
    await call();
    expect(lastCall().url).toBe(url);
  });

  it('builds the slash-commands socket URL from what it is given', () => {
    expect(
      agentsApi.getSlashCommandsStreamUrl(BaseCodingAgent.CLAUDE_CODE)
    ).toBe('/api/agents/slash-commands/ws?executor=CLAUDE_CODE');
    expect(
      agentsApi.getSlashCommandsStreamUrl(BaseCodingAgent.CODEX, {
        workspaceId: 'w 1',
        repoId: 'r1',
      })
    ).toBe(
      '/api/agents/slash-commands/ws?executor=CODEX&workspace_id=w+1&repo_id=r1'
    );
  });

  it('builds the other URLs it hands out without fetching', () => {
    expect(scratchApi.getStreamUrl(ScratchType.DRAFT_TASK, 't1')).toBe(
      '/api/scratch/DRAFT_TASK/t1/stream/ws'
    );
    expect(imagesApi.getImageUrl('i1')).toBe('/api/images/i1/file');
    expect(configApi.getModelDiscoveryStreamUrl()).toBe(
      '/api/agents/models/discover/ws'
    );
    expect(fetchMock).not.toHaveBeenCalled();
  });
});

describe('attemptsApi.getWithSession', () => {
  it('fetches the workspace and its sessions, and attaches the latest', async () => {
    const workspace = { id: 'a1', branch: 'b' } as Workspace;
    const sessions = [{ id: 's2' }, { id: 's1' }] as Session[];
    fetchMock.mockImplementation(async (url: string) =>
      url.startsWith('/api/sessions') ? ok(sessions) : ok(workspace)
    );

    await expect(attemptsApi.getWithSession('a1')).resolves.toEqual({
      ...workspace,
      session: sessions[0],
    });
    expect(fetchMock.mock.calls.map(([u]) => u).sort()).toEqual([
      '/api/sessions?workspace_id=a1',
      '/api/task-attempts/a1',
    ]);
  });

  it('has no session when the workspace has none yet', async () => {
    fetchMock.mockImplementation(async (url: string) =>
      url.startsWith('/api/sessions') ? ok([]) : ok({ id: 'a1' })
    );
    const result = await attemptsApi.getWithSession('a1');
    expect(result.session).toBeUndefined();
  });
});

describe('imagesApi uploads', () => {
  const file = new File(['png-bytes'], 'shot.png', { type: 'image/png' });

  it.each([
    ['upload', () => imagesApi.upload(file), '/api/images/upload'],
    [
      'uploadForTask',
      () => imagesApi.uploadForTask('t1', file),
      '/api/images/task/t1/upload',
    ],
    [
      'uploadForAttempt',
      () => imagesApi.uploadForAttempt('a1', file),
      '/api/task-attempts/a1/images/upload',
    ],
  ])('%s posts the file as multipart form data', async (_name, call, url) => {
    fetchMock.mockResolvedValue(ok({ id: 'img1' }));
    await expect(call()).resolves.toEqual({ id: 'img1' });

    const { url: calledUrl, init } = lastCall();
    expect(calledUrl).toBe(url);
    expect(init.method).toBe('POST');
    expect(init.credentials).toBe('include');
    // No JSON Content-Type: the browser must set the multipart boundary.
    expect(init.headers).toBeUndefined();
    const form = init.body as FormData;
    expect(form).toBeInstanceOf(FormData);
    expect((form.get('image') as File).name).toBe('shot.png');
  });

  it.each([
    ['upload', () => imagesApi.upload(file)],
    ['uploadForTask', () => imagesApi.uploadForTask('t1', file)],
    ['uploadForAttempt', () => imagesApi.uploadForAttempt('a1', file)],
  ])('%s reports the server’s text on failure', async (_name, call) => {
    fetchMock.mockResolvedValue(
      new Response('file too large', { status: 413 })
    );
    await expect(call()).rejects.toMatchObject({
      name: 'ApiError',
      message: 'Failed to upload image: file too large',
      status: 413,
    });
  });
});

describe('mcpServersApi.save', () => {
  const save = () =>
    mcpServersApi.save(
      { executor: BaseCodingAgent.CLAUDE_CODE },
      { servers: { a: {} } }
    );

  it('POSTs the servers to the executor’s config', async () => {
    fetchMock.mockResolvedValue(ok('Updated'));
    await expect(save()).resolves.toBeUndefined();
    const { url, init, body } = lastCall();
    expect(url).toBe('/api/mcp-config?executor=CLAUDE_CODE');
    expect(init.method).toBe('POST');
    expect(body).toEqual({ servers: { a: {} } });
  });

  it('throws the server message on an HTTP error', async () => {
    fetchMock.mockResolvedValue(
      jsonResponse({ message: 'Executor not found' }, { status: 400 })
    );
    await expect(save()).rejects.toMatchObject({
      name: 'ApiError',
      message: 'Executor not found',
      status: 400,
    });
  });

  it('has a fallback message when the error body has none', async () => {
    fetchMock.mockResolvedValue(jsonResponse({}, { status: 500 }));
    await expect(save()).rejects.toThrow('Failed to save MCP servers');
  });

  // BUG: `save` only looks at the HTTP status. The server's
  // `update_mcp_servers` (crates/server/src/routes/config.rs) reports
  // "This executor does not support MCP servers", "Could not determine config
  // file path" and "Failed to update MCP servers: ..." as HTTP 200 with
  // `success: false`, so a failed write resolves here and the MCP settings
  // page shows "saved". It should go through `handleApiResponse` like every
  // other endpoint.
  it.skip('rejects when the server answers `success: false`', async () => {
    fetchMock.mockResolvedValue(
      jsonResponse({
        success: false,
        message: 'Failed to update MCP servers: permission denied',
      })
    );
    await expect(save()).rejects.toThrow(
      'Failed to update MCP servers: permission denied'
    );
  });
});

describe('routes', () => {
  // The URL, verb and body each call sends. Bodies are what the Rust handler
  // deserializes, so a renamed field is a silent runtime failure.
  type Case = [
    name: string,
    call: () => Promise<unknown>,
    url: string,
    method: string,
    body?: unknown,
  ];
  const ep = { executor: BaseCodingAgent.CLAUDE_CODE, variant: null };

  // One route per line: this reads as a table.
  // prettier-ignore
  const cases: Case[] = [
    // projects
    ['projects.create', () => projectsApi.create({ name: 'P', repositories: [] }), '/api/projects', 'POST', { name: 'P', repositories: [] }],
    ['projects.update', () => projectsApi.update('p1', { name: 'Q' } as never), '/api/projects/p1', 'PUT', { name: 'Q' }],
    ['projects.delete', () => projectsApi.delete('p1'), '/api/projects/p1', 'DELETE'],
    ['projects.openEditor', () => projectsApi.openEditor('p1', { editor_type: null, file_path: null }), '/api/projects/p1/open-editor', 'POST', { editor_type: null, file_path: null }],
    ['projects.getRepositories', () => projectsApi.getRepositories('p1'), '/api/projects/p1/repositories', 'GET'],
    ['projects.addRepository', () => projectsApi.addRepository('p1', { display_name: 'R', git_repo_path: '/r' }), '/api/projects/p1/repositories', 'POST', { display_name: 'R', git_repo_path: '/r' }],
    ['projects.deleteRepository', () => projectsApi.deleteRepository('p1', 'r1'), '/api/projects/p1/repositories/r1', 'DELETE'],
    // tasks
    ['tasks.getById', () => tasksApi.getById('t1'), '/api/tasks/t1', 'GET'],
    ['tasks.create', () => tasksApi.create({ title: 'T' } as never), '/api/tasks', 'POST', { title: 'T' }],
    ['tasks.createAndStart', () => tasksApi.createAndStart({ task: { title: 'T' } } as never), '/api/tasks/create-and-start', 'POST', { task: { title: 'T' } }],
    ['tasks.update', () => tasksApi.update('t1', { title: 'U' } as never), '/api/tasks/t1', 'PUT', { title: 'U' }],
    ['tasks.reorder', () => tasksApi.reorder('t1', { status: 'todo', before_task_id: 't2' } as never), '/api/tasks/t1/reorder', 'POST', { status: 'todo', before_task_id: 't2' }],
    ['tasks.delete', () => tasksApi.delete('t1'), '/api/tasks/t1', 'DELETE'],
    // sessions
    ['sessions.getByWorkspace', () => sessionsApi.getByWorkspace('w1'), '/api/sessions?workspace_id=w1', 'GET'],
    ['sessions.getById', () => sessionsApi.getById('s1'), '/api/sessions/s1', 'GET'],
    ['sessions.create', () => sessionsApi.create({ workspace_id: 'w1', executor: 'CODEX' }), '/api/sessions', 'POST', { workspace_id: 'w1', executor: 'CODEX' }],
    ['sessions.followUp', () => sessionsApi.followUp('s1', { prompt: 'hi' } as never), '/api/sessions/s1/follow-up', 'POST', { prompt: 'hi' }],
    ['sessions.startReview', () => sessionsApi.startReview('s1', { prompt: 'r' } as never), '/api/sessions/s1/review', 'POST', { prompt: 'r' }],
    ['sessions.reset', () => sessionsApi.reset('s1', { process_id: 'p1' } as never), '/api/sessions/s1/reset', 'POST', { process_id: 'p1' }],
    // attempts
    ['attempts.getChildren', () => attemptsApi.getChildren('a1'), '/api/task-attempts/a1/children', 'GET'],
    ['attempts.getAll', () => attemptsApi.getAll('t1'), '/api/task-attempts?task_id=t1', 'GET'],
    ['attempts.getAllWorkspaces', () => attemptsApi.getAllWorkspaces(), '/api/task-attempts', 'GET'],
    ['attempts.getCount', () => attemptsApi.getCount(), '/api/task-attempts/count', 'GET'],
    ['attempts.get', () => attemptsApi.get('a1'), '/api/task-attempts/a1', 'GET'],
    ['attempts.update', () => attemptsApi.update('a1', { archived: true }), '/api/task-attempts/a1', 'PUT', { archived: true }],
    ['attempts.create', () => attemptsApi.create({ task_id: 't1' } as never), '/api/task-attempts', 'POST', { task_id: 't1' }],
    ['attempts.stop', () => attemptsApi.stop('a1'), '/api/task-attempts/a1/stop', 'POST'],
    ['attempts.getBackgroundProcesses', () => attemptsApi.getBackgroundProcesses('a1'), '/api/task-attempts/a1/background-processes', 'GET'],
    ['attempts.stopBackgroundProcesses', () => attemptsApi.stopBackgroundProcesses('a1'), '/api/task-attempts/a1/background-processes/stop', 'POST'],
    ['attempts.delete', () => attemptsApi.delete('a1'), '/api/task-attempts/a1', 'DELETE'],
    ['attempts.runAgentSetup', () => attemptsApi.runAgentSetup('a1', { executor_profile_id: ep } as never), '/api/task-attempts/a1/run-agent-setup', 'POST', { executor_profile_id: ep }],
    ['attempts.openEditor', () => attemptsApi.openEditor('a1', { editor_type: null, file_path: 'x' }), '/api/task-attempts/a1/open-editor', 'POST', { editor_type: null, file_path: 'x' }],
    ['attempts.getBranchStatus', () => attemptsApi.getBranchStatus('a1'), '/api/task-attempts/a1/branch-status', 'GET'],
    ['attempts.getRepos', () => attemptsApi.getRepos('a1'), '/api/task-attempts/a1/repos', 'GET'],
    ['attempts.getFirstUserMessage', () => attemptsApi.getFirstUserMessage('a1'), '/api/task-attempts/a1/first-message', 'GET'],
    ['attempts.merge', () => attemptsApi.merge('a1', { repo_id: 'r1' }), '/api/task-attempts/a1/merge', 'POST', { repo_id: 'r1' }],
    ['attempts.forcePush', () => attemptsApi.forcePush('a1', { repo_id: 'r1' }), '/api/task-attempts/a1/push/force', 'POST', { repo_id: 'r1' }],
    ['attempts.rebase', () => attemptsApi.rebase('a1', { repo_id: 'r1', old_base_branch: null, new_base_branch: 'main' }), '/api/task-attempts/a1/rebase', 'POST', { repo_id: 'r1', old_base_branch: null, new_base_branch: 'main' }],
    ['attempts.change_target_branch', () => attemptsApi.change_target_branch('a1', { repo_id: 'r1', new_target_branch: 'dev' }), '/api/task-attempts/a1/change-target-branch', 'POST', { repo_id: 'r1', new_target_branch: 'dev' }],
    ['attempts.renameBranch', () => attemptsApi.renameBranch('a1', 'feat/x'), '/api/task-attempts/a1/rename-branch', 'POST', { new_branch_name: 'feat/x' }],
    ['attempts.abortConflicts', () => attemptsApi.abortConflicts('a1', { repo_id: 'r1' }), '/api/task-attempts/a1/conflicts/abort', 'POST', { repo_id: 'r1' }],
    ['attempts.continueRebase', () => attemptsApi.continueRebase('a1', { repo_id: 'r1' }), '/api/task-attempts/a1/rebase/continue', 'POST', { repo_id: 'r1' }],
    ['attempts.startDevServer', () => attemptsApi.startDevServer('a1'), '/api/task-attempts/a1/start-dev-server', 'POST'],
    ['attempts.setupGhCli', () => attemptsApi.setupGhCli('a1'), '/api/task-attempts/a1/gh-cli-setup', 'POST'],
    ['attempts.runSetupScript', () => attemptsApi.runSetupScript('a1'), '/api/task-attempts/a1/run-setup-script', 'POST'],
    ['attempts.runCleanupScript', () => attemptsApi.runCleanupScript('a1'), '/api/task-attempts/a1/run-cleanup-script', 'POST'],
    ['attempts.runArchiveScript', () => attemptsApi.runArchiveScript('a1'), '/api/task-attempts/a1/run-archive-script', 'POST'],
    ['attempts.markSeen', () => attemptsApi.markSeen('a1'), '/api/task-attempts/a1/mark-seen', 'PUT'],
    // execution processes
    ['processes.getDetails', () => executionProcessesApi.getDetails('p1'), '/api/execution-processes/p1', 'GET'],
    ['processes.getRepoStates', () => executionProcessesApi.getRepoStates('p1'), '/api/execution-processes/p1/repo-states', 'GET'],
    ['processes.stop', () => executionProcessesApi.stopExecutionProcess('p1'), '/api/execution-processes/p1/stop', 'POST'],
    // repos
    ['repos.list', () => repoApi.list(), '/api/repos', 'GET'],
    ['repos.getById', () => repoApi.getById('r1'), '/api/repos/r1', 'GET'],
    ['repos.update', () => repoApi.update('r1', { display_name: 'R' } as never), '/api/repos/r1', 'PUT', { display_name: 'R' }],
    ['repos.register', () => repoApi.register({ path: '/r' }), '/api/repos', 'POST', { path: '/r' }],
    ['repos.getBranches', () => repoApi.getBranches('r1'), '/api/repos/r1/branches', 'GET'],
    ['repos.init', () => repoApi.init({ parent_path: '/p', folder_name: 'f' }), '/api/repos/init', 'POST', { parent_path: '/p', folder_name: 'f' }],
    ['repos.getBatch', () => repoApi.getBatch(['r1', 'r2']), '/api/repos/batch', 'POST', { ids: ['r1', 'r2'] }],
    ['repos.openEditor', () => repoApi.openEditor('r1', { editor_type: null, file_path: null }), '/api/repos/r1/open-editor', 'POST', { editor_type: null, file_path: null }],
    ['repos.listRemotes', () => repoApi.listRemotes('r1'), '/api/repos/r1/remotes', 'GET'],
    // config
    ['config.getConfig', () => configApi.getConfig(), '/api/info', 'GET'],
    ['config.saveConfig', () => configApi.saveConfig({ theme: 'DARK' } as never), '/api/config', 'PUT', { theme: 'DARK' }],
    // tags
    ['tags.create', () => tagsApi.create({ tag_name: 'x', content: 'y' }), '/api/tags', 'POST', { tag_name: 'x', content: 'y' }],
    ['tags.update', () => tagsApi.update('g1', { tag_name: 'x', content: null } as never), '/api/tags/g1', 'PUT', { tag_name: 'x', content: null }],
    ['tags.delete', () => tagsApi.delete('g1'), '/api/tags/g1', 'DELETE'],
    // profiles, images
    ['profiles.load', () => profilesApi.load(), '/api/profiles', 'GET'],
    ['images.delete', () => imagesApi.delete('i1'), '/api/images/i1', 'DELETE'],
    ['images.getTaskImages', () => imagesApi.getTaskImages('t1'), '/api/images/task/t1', 'GET'],
    // scratch
    ['scratch.create', () => scratchApi.create(ScratchType.DRAFT_TASK, 't1', { payload: { type: 'DRAFT_TASK', data: 'd' } }), '/api/scratch/DRAFT_TASK/t1', 'POST', { payload: { type: 'DRAFT_TASK', data: 'd' } }],
    ['scratch.get', () => scratchApi.get(ScratchType.DRAFT_TASK, 't1'), '/api/scratch/DRAFT_TASK/t1', 'GET'],
    // queue, schedule
    ['queue.queue', () => queueApi.queue('s1', { message: 'm', executor_profile_id: ep }), '/api/sessions/s1/queue', 'POST', { message: 'm', executor_profile_id: ep }],
    ['queue.cancel', () => queueApi.cancel('s1'), '/api/sessions/s1/queue', 'DELETE'],
    ['queue.getStatus', () => queueApi.getStatus('s1'), '/api/sessions/s1/queue', 'GET'],
    ['schedule.schedule', () => scheduleApi.schedule('s1', { prompt: 'p', executor_profile_id: ep, scheduled_for: '2027-01-01T00:00:00.000Z' }), '/api/sessions/s1/schedule', 'PUT', { prompt: 'p', executor_profile_id: ep, scheduled_for: '2027-01-01T00:00:00.000Z' }],
    ['schedule.cancel', () => scheduleApi.cancel('s1'), '/api/sessions/s1/schedule', 'DELETE'],
    ['schedule.get', () => scheduleApi.get('s1'), '/api/sessions/s1/schedule', 'GET'],
    ['serverTime.get', () => serverTimeApi.get(), '/api/server-time', 'GET'],
  ];

  it.each(cases)('%s', async (_name, call, url, method, body) => {
    fetchMock.mockResolvedValue(ok());
    await call();
    const { url: calledUrl, init, body: sent } = lastCall();
    expect(calledUrl).toBe(url);
    expect(init.method ?? 'GET').toBe(method);
    expect(sent).toEqual(body);
  });

  it('asks the browser not to cache reads that must be fresh', async () => {
    fetchMock.mockImplementation(async () => ok());
    await configApi.getConfig();
    await serverTimeApi.get();
    for (const [, init] of fetchMock.mock.calls) {
      expect(init.cache).toBe('no-store');
    }
  });
});
