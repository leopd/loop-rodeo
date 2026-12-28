import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  ExecutionProcess,
  Repo,
  RepoWithTargetBranch,
} from 'shared/types';
import { makeQueryClient } from '@/test/render';

const state = vi.hoisted(() => ({
  // Processes the session stream would deliver, by session id.
  processesBySession: {} as Record<string, ExecutionProcess[]>,
}));

const api = vi.hoisted(() => ({
  getById: vi.fn(),
  update: vi.fn(),
  runSetupScript: vi.fn(),
  runCleanupScript: vi.fn(),
  runArchiveScript: vi.fn(),
  startDevServer: vi.fn(),
}));

// `t` must be stable: the dialog refetches the script whenever it changes.
const t = vi.hoisted(
  () => (key: string, opts?: { exitCode?: number }) =>
    opts?.exitCode !== undefined ? `${key}:${opts.exitCode}` : key
);
vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t }),
}));
vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));
vi.mock('@/lib/api', () => ({
  repoApi: { getById: api.getById, update: api.update },
  attemptsApi: {
    runSetupScript: api.runSetupScript,
    runCleanupScript: api.runCleanupScript,
    runArchiveScript: api.runArchiveScript,
    startDevServer: api.startDevServer,
  },
}));
vi.mock('@/hooks/useExecutionProcesses', () => ({
  useExecutionProcesses: (sessionId?: string) => ({
    executionProcesses: sessionId
      ? (state.processesBySession[sessionId] ?? [])
      : [],
  }),
}));
vi.mock('@/hooks/useLogStream', () => ({
  useLogStream: (processId: string) => ({
    logs: processId
      ? [
          { type: 'STDOUT', content: `out of ${processId}` },
          { type: 'STDERR', content: 'warn' },
          { type: 'NORMALIZED_ENTRY', content: {} },
        ]
      : [],
    error: null,
  }),
}));
vi.mock('@/components/ui-new/containers/VirtualizedProcessLogs', () => ({
  VirtualizedProcessLogs: ({ logs }: { logs: { content: string }[] }) => (
    <ul aria-label="logs">
      {logs.map((l, i) => (
        <li key={i}>{l.content}</li>
      ))}
    </ul>
  ),
}));

import {
  ScriptFixerDialog,
  type ScriptFixerDialogProps,
  type ScriptFixerDialogResult,
} from './ScriptFixerDialog';

const repoRow = (id: string): RepoWithTargetBranch =>
  ({
    id,
    path: `/src/${id}`,
    display_name: `Repo ${id}`,
    target_branch: 'main',
  }) as RepoWithTargetBranch;

const repoScripts: Record<string, Partial<Repo>> = {
  r1: { setup_script: 'npm ci', dev_server_script: 'npm run dev' },
  r2: { setup_script: 'make deps', dev_server_script: null },
};

const proc = (overrides: Partial<ExecutionProcess>): ExecutionProcess =>
  ({
    id: 'proc-1',
    session_id: 's1',
    run_reason: 'setupscript',
    status: 'completed',
    exit_code: 0n,
    dropped: false,
    created_at: '2026-01-01T00:00:00Z',
    ...overrides,
  }) as ExecutionProcess;

const show = async (props: Partial<ScriptFixerDialogProps> = {}) => {
  render(
    <QueryClientProvider client={makeQueryClient()}>
      <NiceModal.Provider>
        <div />
      </NiceModal.Provider>
    </QueryClientProvider>
  );
  let result!: Promise<ScriptFixerDialogResult>;
  await act(async () => {
    result = ScriptFixerDialog.show({
      scriptType: 'setup',
      repos: [repoRow('r1')],
      workspaceId: 'ws1',
      ...props,
    });
  });
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

const editor = () =>
  screen.findByRole('textbox') as Promise<HTMLTextAreaElement>;
const button = (name: string) =>
  screen.getByRole('button', { name }) as HTMLButtonElement;

beforeEach(() => {
  state.processesBySession = {};
  for (const fn of Object.values(api)) fn.mockReset();
  api.getById.mockImplementation(async (id: string) => repoScripts[id]);
  api.update.mockResolvedValue({});
});

afterEach(async () => {
  await act(async () => ScriptFixerDialog.remove());
  cleanup();
});

describe('ScriptFixerDialog', () => {
  it("loads the repo's script of the right type", async () => {
    await show({ scriptType: 'dev_server' });
    expect((await editor()).value).toBe('npm run dev');
    expect(api.getById).toHaveBeenCalledWith('r1');
    expect(screen.getByText('scriptFixer.devServerTitle')).toBeTruthy();
  });

  it('enables Save only once the script is edited, and saves just that field', async () => {
    const { result } = await show();
    const textarea = await editor();
    expect(button('scriptFixer.saveButton').disabled).toBe(true);

    fireEvent.change(textarea, { target: { value: '  pnpm i \n' } });
    expect(button('scriptFixer.saveButton').disabled).toBe(false);
    fireEvent.click(button('scriptFixer.saveButton'));

    expect(await result).toEqual({ action: 'saved' });
    expect(api.update).toHaveBeenCalledWith('r1', { setup_script: 'pnpm i' });
    expect(api.runSetupScript).not.toHaveBeenCalled();
  });

  it('shows a save error and stays open', async () => {
    api.update.mockRejectedValue(new Error('disk full'));
    await show();
    fireEvent.change(await editor(), { target: { value: 'x' } });
    fireEvent.click(button('scriptFixer.saveButton'));
    expect(await screen.findByText('disk full')).toBeTruthy();
    expect(button('scriptFixer.saveButton').disabled).toBe(false);
  });

  it('shows an error when the script cannot be loaded', async () => {
    api.getById.mockRejectedValue(new Error('no such repo'));
    await show();
    expect(await screen.findByText('no such repo')).toBeTruthy();
  });

  it('Close resolves as canceled without saving', async () => {
    const { result } = await show();
    fireEvent.change(await editor(), { target: { value: 'changed' } });
    fireEvent.click(button('common:buttons.close'));
    expect(await result).toEqual({ action: 'canceled' });
    expect(api.update).not.toHaveBeenCalled();
  });

  it('with several repos, switching repo loads and saves that repo', async () => {
    await show({ repos: [repoRow('r1'), repoRow('r2')] });
    expect((await editor()).value).toBe('npm ci');

    fireEvent.change(screen.getByLabelText('scriptFixer.selectRepo'), {
      target: { value: 'r2' },
    });
    await waitFor(async () => expect((await editor()).value).toBe('make deps'));
    fireEvent.change(await editor(), { target: { value: 'make all' } });
    fireEvent.click(button('scriptFixer.saveButton'));
    await waitFor(() =>
      expect(api.update).toHaveBeenCalledWith('r2', {
        setup_script: 'make all',
      })
    );
  });

  it('starts on the initial repo when given one', async () => {
    await show({
      repos: [repoRow('r1'), repoRow('r2')],
      initialRepoId: 'r2',
    });
    expect((await editor()).value).toBe('make deps');
  });

  it('hides the repo picker with a single repo', async () => {
    await show();
    await editor();
    expect(screen.queryByLabelText('scriptFixer.selectRepo')).toBeNull();
  });

  it('Save and test saves, runs the script and shows the new run', async () => {
    state.processesBySession.s2 = [
      proc({ id: 'run-2', session_id: 's2', status: 'running' as never }),
    ];
    api.runSetupScript.mockResolvedValue({
      success: true,
      data: { session_id: 's2' },
    });
    await show();
    expect(screen.getByText('scriptFixer.noLogs')).toBeTruthy();
    fireEvent.change(await editor(), { target: { value: 'npm ci --silent' } });
    fireEvent.click(button('scriptFixer.saveAndTestButton'));

    expect(await screen.findByText('out of run-2')).toBeTruthy();
    expect(api.update).toHaveBeenCalledWith('r1', {
      setup_script: 'npm ci --silent',
    });
    expect(api.runSetupScript).toHaveBeenCalledWith('ws1');
    expect(screen.getByText('scriptFixer.statusRunning')).toBeTruthy();
    // Only stdout/stderr are shown.
    expect(screen.getByLabelText('logs').children).toHaveLength(2);
    // The dialog stays open, and Save is off again as nothing is unsaved.
    expect(button('scriptFixer.saveButton').disabled).toBe(true);
  });

  it.each([
    ['cleanup', 'runCleanupScript'],
    ['archive', 'runArchiveScript'],
  ] as const)('Save and test runs the %s script', async (scriptType, fn) => {
    api[fn].mockResolvedValue({ success: true, data: { session_id: 's9' } });
    await show({ scriptType });
    await editor();
    fireEvent.click(button('scriptFixer.saveAndTestButton'));
    await waitFor(() => expect(api[fn]).toHaveBeenCalledWith('ws1'));
    expect(api.update).toHaveBeenCalledWith('r1', {
      [`${scriptType}_script`]: null,
    });
  });

  it('Save and test starts the dev server for the dev server script', async () => {
    state.processesBySession.s3 = [
      proc({ id: 'dev-1', run_reason: 'devserver', exit_code: 1n }),
    ];
    api.startDevServer.mockResolvedValue([{ session_id: 's3' }]);
    await show({ scriptType: 'dev_server' });
    await editor();
    fireEvent.click(button('scriptFixer.saveAndTestButton'));
    expect(await screen.findByText('scriptFixer.statusFailed:1')).toBeTruthy();
    expect(api.startDevServer).toHaveBeenCalledWith('ws1');
  });

  it('shows a Save and test failure', async () => {
    api.runSetupScript.mockRejectedValue(new Error('workspace gone'));
    await show();
    await editor();
    fireEvent.click(button('scriptFixer.saveAndTestButton'));
    expect(await screen.findByText('workspace gone')).toBeTruthy();
    expect(button('scriptFixer.saveAndTestButton').disabled).toBe(false);
  });

  it("shows the session's latest run status when opened", async () => {
    state.processesBySession.s1 = [
      proc({ id: 'old', created_at: '2026-01-01T00:00:00Z' }),
      proc({
        id: 'new',
        status: 'killed' as never,
        created_at: '2026-01-02T00:00:00Z',
      }),
    ];
    await show({ sessionId: 's1' });
    expect(await screen.findByText('scriptFixer.statusKilled')).toBeTruthy();
    expect(screen.getByText('out of new')).toBeTruthy();
  });

  it('shows success for a run that exited cleanly', async () => {
    state.processesBySession.s1 = [proc({})];
    await show({ sessionId: 's1' });
    expect(await screen.findByText('scriptFixer.statusSuccess')).toBeTruthy();
  });
});
