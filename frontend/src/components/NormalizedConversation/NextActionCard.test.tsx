import {
  act,
  cleanup,
  fireEvent,
  screen,
  waitFor,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ComponentProps } from 'react';

import { renderWithProviders } from '@/test/render';
import { NextActionCard } from './NextActionCard';

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) => {
      if (opts?.count !== undefined) return `${key}:${opts.count}`;
      if (opts?.agent) return `${key}:${opts.agent}`;
      if (opts?.editor) return `${key}:${opts.editor}`;
      return key;
    },
  }),
}));

const h = vi.hoisted(() => ({
  navigate: vi.fn(),
  openInEditor: vi.fn(),
  start: vi.fn(),
  stop: vi.fn(),
  getWithSession: vi.fn(),
  runAgentSetup: vi.fn(),
  viewProcesses: vi.fn(),
  createAttempt: vi.fn(),
  gitActions: vi.fn(),
  diff: { fileCount: 0, added: 0, deleted: 0, error: null as unknown },
  dev: {
    isStarting: false,
    isStopping: false,
    runningDevServers: [] as Array<{ id: string }>,
    devServerProcesses: [] as Array<{ id: string }>,
  },
  hasDevScript: true,
  config: { use_editor: true, editor: { editor_type: 'VS_CODE' } } as Record<
    string,
    unknown
  >,
  capabilities: {} as Record<string, string[]>,
}));

vi.mock('react-router-dom', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-router-dom')>()),
  useNavigate: () => h.navigate,
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ config: h.config, capabilities: h.capabilities }),
}));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'p1' }),
}));
vi.mock('@/hooks/useOpenInEditor', () => ({
  useOpenInEditor: () => h.openInEditor,
}));
vi.mock('@/hooks/useDiffSummary', () => ({
  useDiffSummary: () => h.diff,
}));
vi.mock('@/hooks/useDevServer', () => ({
  useDevServer: () => ({ ...h.dev, start: h.start, stop: h.stop }),
}));
vi.mock('@/hooks/useHasDevServerScript', () => ({
  useHasDevServerScript: () => ({ data: h.hasDevScript }),
}));
vi.mock('@/lib/api', () => ({
  attemptsApi: {
    getWithSession: h.getWithSession,
    runAgentSetup: h.runAgentSetup,
  },
}));
vi.mock('@/components/dialogs/tasks/ViewProcessesDialog', () => ({
  ViewProcessesDialog: { show: h.viewProcesses },
}));
vi.mock('@/components/dialogs/tasks/CreateAttemptDialog', () => ({
  CreateAttemptDialog: { show: h.createAttempt },
}));
vi.mock('@/components/dialogs/tasks/GitActionsDialog', () => ({
  GitActionsDialog: { show: h.gitActions },
}));

beforeEach(() => {
  h.diff = { fileCount: 0, added: 0, deleted: 0, error: null };
  h.dev = {
    isStarting: false,
    isStopping: false,
    runningDevServers: [],
    devServerProcesses: [],
  };
  h.hasDevScript = true;
  h.config = { use_editor: true, editor: { editor_type: 'VS_CODE' } };
  h.capabilities = {};
  h.getWithSession.mockResolvedValue({
    id: 'a1',
    task_id: 'task-1',
    session: { id: 's1', executor: 'CLAUDE_CODE' },
  });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

type Props = ComponentProps<typeof NextActionCard>;
const renderCard = (props: Partial<Props> = {}) =>
  renderWithProviders(
    <NextActionCard
      attemptId="a1"
      sessionId="s1"
      containerRef="/tmp/wt"
      failed={false}
      execution_processes={1}
      {...props}
    />
  );

const btn = (name: string) =>
  screen.getByRole('button', { name }) as HTMLButtonElement;
const queryBtn = (name: string) => screen.queryByRole('button', { name });

describe('when it renders at all', () => {
  it('is an empty spacer after a successful run with no changes', () => {
    const { container } = renderCard();
    expect(container.textContent).toBe('');
    expect(container.querySelector('.h-24')).not.toBeNull();
  });

  it('is an empty spacer after a failure with many processes and no changes', () => {
    const { container } = renderCard({ failed: true, execution_processes: 3 });
    expect(container.textContent).toBe('');
  });

  it('shows the summary after an early failure even with no changes', () => {
    renderCard({ failed: true, execution_processes: 2 });
    expect(screen.getByText('attempt.labels.summaryAndActions')).toBeTruthy();
    // No changes, so no icon toolbar.
    expect(queryBtn('attempt.gitActions')).toBeNull();
  });

  it('shows the summary when files changed, with diff counts', () => {
    h.diff = { fileCount: 3, added: 10, deleted: 4, error: null };
    renderCard();
    const summary = screen.getAllByRole('button', { name: 'attempt.diffs' })[0];
    expect(summary.textContent).toBe('diff.filesChanged:3•+10•-4');
  });

  it('hides the diff summary when the diff failed to load', () => {
    h.diff = { fileCount: 2, added: 1, deleted: 1, error: new Error('x') };
    renderCard();
    expect(screen.queryByText('diff.filesChanged:2')).toBeNull();
  });
});

describe('toolbar actions', () => {
  beforeEach(() => {
    h.diff = { fileCount: 1, added: 1, deleted: 0, error: null };
  });

  it('opens the diffs view from either diff button', () => {
    renderCard();
    const [summary, icon] = screen.getAllByRole('button', {
      name: 'attempt.diffs',
    });
    fireEvent.click(summary);
    fireEvent.click(icon);
    expect(h.navigate).toHaveBeenCalledTimes(2);
    expect(h.navigate).toHaveBeenCalledWith({ search: '?view=diffs' });
  });

  it('copies the worktree path and shows a check briefly', async () => {
    vi.useFakeTimers();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    try {
      const { container } = renderCard();
      await act(async () => {
        fireEvent.click(btn('attempt.clickToCopy'));
      });
      expect(writeText).toHaveBeenCalledWith('/tmp/wt');
      expect(container.querySelector('svg.lucide-check')).not.toBeNull();
      act(() => {
        vi.advanceTimersByTime(2000);
      });
      expect(container.querySelector('svg.lucide-check')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('has no copy button without a worktree path', () => {
    renderCard({ containerRef: null });
    expect(queryBtn('attempt.clickToCopy')).toBeNull();
  });

  it('opens the editor, named after the configured IDE', () => {
    renderCard();
    fireEvent.click(btn('attempt.openInEditor:VS Code'));
    expect(h.openInEditor).toHaveBeenCalled();
  });

  it('has no editor button when the user turned editors off', () => {
    h.config = { use_editor: false };
    renderCard();
    expect(screen.queryByRole('button', { name: /openInEditor/ })).toBeNull();
  });

  it('starts the dev server when none is running', () => {
    renderCard();
    fireEvent.click(btn('attempt.startDev'));
    expect(h.start).toHaveBeenCalled();
    expect(h.stop).not.toHaveBeenCalled();
  });

  it('stops a running dev server and links to its logs', () => {
    h.dev.runningDevServers = [{ id: 'dev-1' }];
    h.dev.devServerProcesses = [{ id: 'dev-1' }];
    renderCard();
    fireEvent.click(btn('attempt.pauseDev'));
    expect(h.stop).toHaveBeenCalled();

    fireEvent.click(btn('attempt.viewDevLogs'));
    expect(h.viewProcesses).toHaveBeenCalledWith({
      sessionId: 's1',
      initialProcessId: 'dev-1',
    });
  });

  it('has no dev log button before any dev server ran', () => {
    renderCard();
    expect(queryBtn('attempt.viewDevLogs')).toBeNull();
  });

  it('disables the dev server button when the project has no dev script', () => {
    h.hasDevScript = false;
    renderCard();
    expect(btn('attempt.startDev').disabled).toBe(true);
  });

  it('disables the dev server button while it is starting', () => {
    h.dev.isStarting = true;
    renderCard();
    expect(btn('attempt.startDev').disabled).toBe(true);
  });

  it('opens git actions for the attempt and task', () => {
    const task = { id: 'task-1' } as Props['task'];
    renderCard({ task });
    fireEvent.click(btn('attempt.gitActions'));
    expect(h.gitActions).toHaveBeenCalledWith({ attemptId: 'a1', task });
  });

  it('disables attempt-scoped buttons when there is no attempt', () => {
    renderCard({ attemptId: undefined });
    expect(btn('attempt.gitActions').disabled).toBe(true);
    expect(btn('attempt.startDev').disabled).toBe(true);
  });
});

describe('after a failure', () => {
  it('offers Try again once the attempt has loaded, opening a new attempt', async () => {
    renderCard({ failed: true, execution_processes: 2 });
    const tryAgain = btn('attempt.tryAgain');
    expect(tryAgain.disabled).toBe(true);
    await waitFor(() => expect(tryAgain.disabled).toBe(false));
    expect(h.getWithSession).toHaveBeenCalledWith('a1');
    fireEvent.click(tryAgain);
    expect(h.createAttempt).toHaveBeenCalledWith({ taskId: 'task-1' });
  });

  it('does not fetch the attempt for a successful run', () => {
    h.diff = { fileCount: 1, added: 0, deleted: 0, error: null };
    renderCard();
    expect(h.getWithSession).not.toHaveBeenCalled();
  });

  it('does not offer Try again after more than two processes', () => {
    h.diff = { fileCount: 1, added: 0, deleted: 0, error: null };
    renderCard({ failed: true, execution_processes: 3 });
    expect(queryBtn('attempt.tryAgain')).toBeNull();
  });

  it('offers Run setup instead when the agent needs setup', async () => {
    h.capabilities = { CLAUDE_CODE: ['SETUP_HELPER'] };
    h.runAgentSetup.mockResolvedValue(undefined);
    renderCard({ failed: true, execution_processes: 5, needsSetup: true });
    expect(queryBtn('attempt.tryAgain')).toBeNull();
    const runSetup = btn('attempt.runSetup');
    await waitFor(() => expect(runSetup.disabled).toBe(false));
    expect(screen.getByText('attempt.setupHelpText:CLAUDE_CODE')).toBeTruthy();

    await act(async () => {
      fireEvent.click(runSetup);
    });
    expect(h.runAgentSetup).toHaveBeenCalledWith('a1', {
      executor_profile_id: { executor: 'CLAUDE_CODE', variant: null },
    });
  });

  it('omits the setup help text when the agent has no setup helper', async () => {
    renderCard({ failed: true, execution_processes: 1, needsSetup: true });
    await waitFor(() => expect(btn('attempt.runSetup').disabled).toBe(false));
    expect(screen.queryByText(/attempt\.setupHelpText/)).toBeNull();
  });

  it('logs rather than throws when running setup fails', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {});
    h.runAgentSetup.mockRejectedValue(new Error('nope'));
    renderCard({ failed: true, execution_processes: 1, needsSetup: true });
    const runSetup = btn('attempt.runSetup');
    await waitFor(() => expect(runSetup.disabled).toBe(false));
    await act(async () => {
      fireEvent.click(runSetup);
    });
    expect(err).toHaveBeenCalledWith('Failed to run setup:', expect.any(Error));
    err.mockRestore();
  });
});
