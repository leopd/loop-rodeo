import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { RepoBranchStatus, Workspace } from 'shared/types';

// What the toolbar tells the user while a rebase is under way and after it.
// The rebase itself is a promise the test settles by hand, so "nothing on
// screen for many seconds" would show up here as a missing assertion target.
const rebase = vi.hoisted(() => ({
  call: vi.fn(),
  settle: null as null | { resolve: () => void; reject: (e: unknown) => void },
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('@/hooks/useDiffStream', () => ({
  useDiffStream: () => ({ diffs: [], error: null }),
}));
vi.mock('@/hooks/useAttemptRepo', () => ({
  useAttemptRepo: () => ({
    repos: [{ id: 'repo-1', display_name: 'demo' }],
    selectedRepoId: 'repo-1',
    setSelectedRepoId: vi.fn(),
  }),
}));
vi.mock('@/hooks', () => ({ useRepoBranches: () => ({ data: [] }) }));
vi.mock('@/hooks/useGitOperations', () => ({
  useGitOperations: () => ({
    actions: {
      rebase: (args: unknown) => {
        rebase.call(args);
        return new Promise<void>((resolve, reject) => {
          rebase.settle = { resolve, reject };
        });
      },
      merge: vi.fn(),
      changeTargetBranch: vi.fn(),
    },
    states: { changeTargetBranchPending: false },
  }),
}));
vi.mock('@/components/tasks/RepoSelector', () => ({ default: () => null }));
vi.mock('@/components/dialogs/tasks/ChangeTargetBranchDialog', () => ({
  ChangeTargetBranchDialog: { show: vi.fn() },
}));
const showRebaseDialog = vi.hoisted(() => vi.fn());
vi.mock('@/components/dialogs/tasks/RebaseDialog', () => ({
  RebaseDialog: { show: showRebaseDialog },
}));

import GitOperations from './GitOperations';

const status = (overrides: Partial<RepoBranchStatus> = {}) =>
  ({
    repo_id: 'repo-1',
    repo_name: 'demo',
    target_branch_name: 'main',
    commits_ahead: 2,
    commits_behind: 3,
    conflicted_files: [],
    is_rebase_in_progress: false,
    is_target_remote: false,
    merges: [],
    ...overrides,
  }) as unknown as RepoBranchStatus;

const attempt = { id: 'attempt-1', branch: 'vk/1234-fix' } as Workspace;

const setup = (
  props: { branchStatus?: RepoBranchStatus[]; isAttemptRunning?: boolean } = {}
) =>
  render(
    <GitOperations
      selectedAttempt={attempt}
      branchStatus={props.branchStatus ?? [status()]}
      isAttemptRunning={props.isAttemptRunning ?? false}
      selectedBranch="main"
      repoDiffStats={[]}
    />
  );

const rebaseButton = (label = 'git.states.rebase') =>
  screen.queryByRole('button', { name: label }) as HTMLButtonElement | null;

/** Tap Rebase and confirm the dialog; the request is then in flight. */
const startRebase = async () => {
  fireEvent.click(rebaseButton()!);
  await waitFor(() => expect(rebase.call).toHaveBeenCalled());
};

beforeEach(() => {
  rebase.call.mockReset();
  rebase.settle = null;
  showRebaseDialog.mockReset();
  showRebaseDialog.mockResolvedValue({
    action: 'confirmed',
    branchName: 'main',
    upstreamBranch: 'main',
  });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('GitOperations rebase', () => {
  it('shows how far behind the branch is before anything is pressed', () => {
    setup();
    expect(screen.getByText(/git.status.behind/)).toBeTruthy();
    expect(rebaseButton()!.disabled).toBe(false);
  });

  it('asks which branch to rebase onto, defaulting to the target', async () => {
    setup();
    await startRebase();

    expect(showRebaseDialog.mock.calls[0][0]).toMatchObject({
      initialTargetBranch: 'main',
      initialUpstreamBranch: 'main',
      repoName: 'demo',
    });
    expect(rebase.call).toHaveBeenCalledWith({
      repoId: 'repo-1',
      newBaseBranch: 'main',
      oldBaseBranch: 'main',
    });
  });

  it('says it is rebasing for as long as the request takes', async () => {
    setup();
    await startRebase();

    // Both where the eye is (the status) and on the button, which is locked.
    expect(screen.getAllByText('git.states.rebasing').length).toBeGreaterThan(
      1
    );
    expect(screen.queryByText(/git.status.behind/)).toBeNull();
    expect(rebaseButton('git.states.rebasing')!.disabled).toBe(true);
  });

  it('confirms a finished rebase, then goes back to normal', async () => {
    setup();
    await startRebase();

    vi.useFakeTimers();
    await act(async () => {
      rebase.settle!.resolve();
    });

    expect(rebaseButton('git.states.rebased')).not.toBeNull();
    expect(screen.queryByText('git.states.rebasing')).toBeNull();

    act(() => {
      vi.advanceTimersByTime(2100);
    });

    expect(rebaseButton('git.states.rebased')).toBeNull();
    expect(rebaseButton()!.disabled).toBe(false);
  });

  it('claims no success when the rebase fails', async () => {
    setup();
    await startRebase();

    await act(async () => {
      rebase.settle!.reject({ success: false, message: 'conflict' });
    });

    expect(rebaseButton('git.states.rebased')).toBeNull();
    expect(screen.queryByText('git.states.rebasing')).toBeNull();
    expect(rebaseButton()).not.toBeNull();
  });

  it('does nothing when the dialog is cancelled', async () => {
    showRebaseDialog.mockResolvedValue({ action: 'canceled' });
    setup();

    fireEvent.click(rebaseButton()!);
    await waitFor(() => expect(showRebaseDialog).toHaveBeenCalled());
    await act(async () => {});

    expect(rebase.call).not.toHaveBeenCalled();
    expect(screen.queryByText('git.states.rebasing')).toBeNull();
  });

  it('shows a rebase stopped on conflicts as conflicts, with rebase locked', () => {
    setup({
      branchStatus: [
        status({ is_rebase_in_progress: true, conflicted_files: ['a.ts'] }),
      ],
    });
    expect(screen.getByText('git.status.conflicts')).toBeTruthy();
    expect(rebaseButton()!.disabled).toBe(true);
  });

  it('shows a rebase the server reports as in progress', () => {
    setup({ branchStatus: [status({ is_rebase_in_progress: true })] });
    expect(screen.getByText('git.states.rebasing')).toBeTruthy();
  });

  it('locks rebase while the agent is running', () => {
    setup({ isAttemptRunning: true });
    expect(rebaseButton()!.disabled).toBe(true);
  });
});
