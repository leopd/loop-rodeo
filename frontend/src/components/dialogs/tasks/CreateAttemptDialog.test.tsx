import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { RepoBranchConfig } from '@/hooks';

type Profile = { executor: string; variant: string | null };

const state = vi.hoisted(() => ({
  configs: [] as RepoBranchConfig[],
  repos: [{ id: 'r1' }] as { id: string }[],
  attempts: [] as { created_at: string; session?: { executor: string } }[],
  task: { parent_workspace_id: null } as { parent_workspace_id: string | null },
  parentAttempt: undefined as { branch: string } | undefined,
  configProfile: { executor: 'CLAUDE_CODE', variant: 'PLAN' } as Profile | null,
  isCreating: false,
  error: null as unknown,
  submit: null as null | { handler: () => void; enabled: boolean },
  looptagsEnabled: false,
  attachedLooptags: 0,
}));

const spies = vi.hoisted(() => ({
  createAttempt: vi.fn(),
  navigate: vi.fn(),
  setRepoBranch: vi.fn(),
  resetBranches: vi.fn(),
  branchSelectionOpts: vi.fn(),
  selectedProfile: vi.fn(),
  onSuccess: null as null | ((a: { id: string }) => void),
}));

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('@/keyboard', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/keyboard')>()),
  useKeySubmitTask: (handler: () => void, opts: { enabled: boolean }) => {
    state.submit = { handler, enabled: opts.enabled };
  },
}));
vi.mock('@/hooks/useAttemptCreation', () => ({
  useAttemptCreation: (opts: { onSuccess: (a: { id: string }) => void }) => {
    spies.onSuccess = opts.onSuccess;
    return {
      createAttempt: spies.createAttempt,
      isCreating: state.isCreating,
      error: state.error,
    };
  },
}));
vi.mock('@/hooks', () => ({
  useNavigateWithSearch: () => spies.navigate,
  useTask: () => ({ data: state.task, isLoading: false }),
  useAttempt: (id?: string) => ({
    data: id ? state.parentAttempt : undefined,
    isLoading: false,
  }),
  useProjectRepos: () => ({ data: state.repos, isLoading: false }),
  useRepoBranchSelection: (opts: unknown) => {
    spies.branchSelectionOpts(opts);
    return {
      configs: state.configs,
      isLoading: false,
      setRepoBranch: spies.setRepoBranch,
      getWorkspaceRepoInputs: () =>
        state.configs.map((c) => ({
          repo_id: c.repoId,
          target_branch: c.targetBranch,
        })),
      reset: spies.resetBranches,
    };
  },
}));
vi.mock('@/hooks/useLooptags', () => ({
  useTaskLooptags: (_taskId: string, enabled: boolean) => ({
    data: enabled
      ? { attached: Array.from({ length: state.attachedLooptags }) }
      : undefined,
  }),
}));
vi.mock('@/hooks/useTaskAttempts', () => ({
  useTaskAttemptsWithSessions: () => ({
    data: state.attempts,
    isLoading: false,
  }),
}));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'p1' }),
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({
    profiles: {},
    config: {
      executor_profile: state.configProfile,
      looptags_enabled: state.looptagsEnabled,
    },
  }),
}));
vi.mock('@/components/settings', () => ({
  ExecutorProfileSelector: ({
    selectedProfile,
    onProfileSelect,
  }: {
    selectedProfile: Profile | null;
    onProfileSelect: (p: Profile) => void;
  }) => {
    spies.selectedProfile(selectedProfile);
    return (
      <button
        onClick={() => onProfileSelect({ executor: 'CODEX', variant: null })}
      >
        pick codex
      </button>
    );
  },
}));
vi.mock('@/components/tasks/RepoBranchSelector', () => ({
  default: ({
    onBranchChange,
  }: {
    onBranchChange: (repoId: string, branch: string) => void;
  }) => <button onClick={() => onBranchChange('r1', 'dev')}>pick dev</button>,
}));

import { CreateAttemptDialog } from './CreateAttemptDialog';

const show = async () => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  await act(async () => {
    void CreateAttemptDialog.show({ taskId: 't1' });
  });
  await screen.findByText('createAttemptDialog.title');
};

const startButton = () =>
  screen.getByRole('button', {
    name: 'createAttemptDialog.start',
  }) as HTMLButtonElement;
const lastSelectedProfile = () => spies.selectedProfile.mock.lastCall?.[0];

const config = (
  repoId: string,
  targetBranch: string | null
): RepoBranchConfig => ({
  repoId,
  repoDisplayName: repoId,
  targetBranch,
  branches: [],
});

beforeEach(() => {
  state.configs = [config('r1', 'main')];
  state.repos = [{ id: 'r1' }];
  state.attempts = [];
  state.task = { parent_workspace_id: null };
  state.parentAttempt = undefined;
  state.configProfile = { executor: 'CLAUDE_CODE', variant: 'PLAN' };
  state.isCreating = false;
  state.error = null;
  state.submit = null;
  state.looptagsEnabled = false;
  state.attachedLooptags = 0;
  spies.createAttempt.mockReset().mockResolvedValue(undefined);
  spies.navigate.mockReset();
  spies.setRepoBranch.mockReset();
  spies.resetBranches.mockReset();
  spies.branchSelectionOpts.mockReset();
  spies.selectedProfile.mockReset();
});

afterEach(async () => {
  await act(async () => CreateAttemptDialog.remove());
  cleanup();
});

describe('CreateAttemptDialog', () => {
  it("starts an attempt with the configured agent and the repos' branches", async () => {
    await show();
    expect(state.submit?.enabled).toBe(true);
    fireEvent.click(startButton());

    await waitFor(() => expect(spies.createAttempt).toHaveBeenCalled());
    expect(spies.createAttempt).toHaveBeenCalledWith({
      profile: { executor: 'CLAUDE_CODE', variant: 'PLAN' },
      repos: [{ repo_id: 'r1', target_branch: 'main' }],
    });
    await waitFor(() =>
      expect(screen.queryByText('createAttemptDialog.title')).toBeNull()
    );
  });

  it('opens the new attempt once it is created', async () => {
    await show();
    spies.onSuccess!({ id: 'a9' });
    expect(spies.navigate).toHaveBeenCalledWith(
      '/local-projects/p1/tasks/t1/attempts/a9'
    );
  });

  it('uses the agent the user picks', async () => {
    await show();
    fireEvent.click(screen.getByText('pick codex'));
    fireEvent.click(startButton());
    await waitFor(() => expect(spies.createAttempt).toHaveBeenCalled());
    expect(spies.createAttempt.mock.calls[0][0].profile).toEqual({
      executor: 'CODEX',
      variant: null,
    });
  });

  it('passes branch picks to the branch selection', async () => {
    await show();
    fireEvent.click(screen.getByText('pick dev'));
    expect(spies.setRepoBranch).toHaveBeenCalledWith('r1', 'dev');
  });

  it("defaults to the latest attempt's agent, keeping the variant only for the configured agent", async () => {
    state.attempts = [
      { created_at: '2026-01-02T00:00:00Z', session: { executor: 'CODEX' } },
      {
        created_at: '2026-01-03T00:00:00Z',
        session: { executor: 'GEMINI' },
      },
      { created_at: '2026-01-01T00:00:00Z', session: { executor: 'AMP' } },
    ];
    await show();
    expect(lastSelectedProfile()).toEqual({
      executor: 'GEMINI',
      variant: null,
    });
  });

  it('keeps the configured variant when the latest attempt used the same agent', async () => {
    state.attempts = [
      {
        created_at: '2026-01-03T00:00:00Z',
        session: { executor: 'CLAUDE_CODE' },
      },
    ];
    await show();
    expect(lastSelectedProfile()).toEqual({
      executor: 'CLAUDE_CODE',
      variant: 'PLAN',
    });
  });

  it("bases a subtask's branch on its parent attempt's branch", async () => {
    state.task = { parent_workspace_id: 'parent-ws' };
    state.parentAttempt = { branch: 'lr/parent' };
    await show();
    expect(spies.branchSelectionOpts).toHaveBeenLastCalledWith(
      expect.objectContaining({ initialBranch: 'lr/parent' })
    );
  });

  it('cannot start without an agent', async () => {
    state.configProfile = null;
    await show();
    expect(startButton().disabled).toBe(true);
    expect(state.submit?.enabled).toBe(false);
    fireEvent.click(screen.getByText('pick codex'));
    expect(startButton().disabled).toBe(false);
  });

  it('cannot start until every repo has a branch', async () => {
    state.configs = [config('r1', 'main'), config('r2', null)];
    await show();
    expect(startButton().disabled).toBe(true);
  });

  it('cannot start in a project with no repos', async () => {
    state.repos = [];
    state.configs = [];
    await show();
    expect(startButton().disabled).toBe(true);
    // The shortcut path is guarded too.
    // handleCreate is async: an un-awaited act would leak into later tests.
    await act(async () => {
      await state.submit!.handler();
    });
    expect(spies.createAttempt).not.toHaveBeenCalled();
  });

  it('shows "creating" and disables both buttons while creating', async () => {
    state.isCreating = true;
    await show();
    const start = screen.getByRole('button', {
      name: 'createAttemptDialog.creating',
    }) as HTMLButtonElement;
    expect(start.disabled).toBe(true);
    expect(
      (
        screen.getByRole('button', {
          name: 'common:buttons.cancel',
        }) as HTMLButtonElement
      ).disabled
    ).toBe(true);
  });

  it('shows an error and stays open when creation fails', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    state.error = new Error('nope');
    spies.createAttempt.mockRejectedValue(new Error('nope'));
    await show();
    expect(screen.getByText('createAttemptDialog.error')).toBeTruthy();
    fireEvent.click(startButton());
    await waitFor(() => expect(spies.createAttempt).toHaveBeenCalled());
    expect(screen.getByText('createAttemptDialog.title')).toBeTruthy();
  });

  it('warns that older attempts lose the looptags only when there are some', async () => {
    state.looptagsEnabled = true;
    state.attachedLooptags = 1;
    state.attempts = [{ created_at: '2026-12-29T00:00:00Z' }];
    await show();
    expect(screen.getByText('looptags:attemptWarning')).toBeTruthy();
  });

  it('says nothing about looptags on a first attempt or with none attached', async () => {
    state.looptagsEnabled = true;
    state.attachedLooptags = 1;
    await show();
    expect(screen.queryByText('looptags:attemptWarning')).toBeNull();
    await act(async () => CreateAttemptDialog.remove());
    cleanup();

    state.attachedLooptags = 0;
    state.attempts = [{ created_at: '2026-12-29T00:00:00Z' }];
    await show();
    expect(screen.queryByText('looptags:attemptWarning')).toBeNull();
  });

  it('Cancel closes without creating', async () => {
    await show();
    fireEvent.click(
      screen.getByRole('button', { name: 'common:buttons.cancel' })
    );
    await waitFor(() =>
      expect(screen.queryByText('createAttemptDialog.title')).toBeNull()
    );
    expect(spies.createAttempt).not.toHaveBeenCalled();
  });
});
