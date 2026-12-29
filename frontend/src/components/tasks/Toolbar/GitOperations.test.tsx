import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Diff, RepoBranchStatus, Workspace } from 'shared/types';
import { makeQueryClient } from '@/test/render';

// What the toolbar offers, and what it says while a merge or rebase is under
// way and after it. Requests are promises the test settles by hand, so
// "nothing on screen for many seconds" would show up here as a missing
// assertion target.

type Deferred = { resolve: () => void; reject: (e: unknown) => void };
const pending = () => {
  let settle!: Deferred;
  const promise = new Promise<void>((resolve, reject) => {
    settle = { resolve, reject };
  });
  return { promise, settle };
};

const git = vi.hoisted(() => ({
  rebase: vi.fn(),
  merge: vi.fn(),
  changeTargetBranch: vi.fn(),
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { count?: number }) =>
      opts?.count === undefined ? key : `${key}:${opts.count}`,
  }),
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
    actions: git,
    states: { changeTargetBranchPending: false },
  }),
}));
vi.mock('@/components/tasks/RepoSelector', () => ({ default: () => null }));
const showTargetDialog = vi.hoisted(() => vi.fn());
vi.mock('@/components/dialogs/tasks/ChangeTargetBranchDialog', () => ({
  ChangeTargetBranchDialog: { show: showTargetDialog },
}));

import GitOperations from './GitOperations';

const status = (overrides: Partial<RepoBranchStatus> = {}) =>
  ({
    repo_id: 'repo-1',
    repo_name: 'demo',
    target_branch_name: 'main',
    commits_ahead: 2,
    commits_behind: 3,
    uncommitted_count: 0,
    untracked_count: 0,
    conflicted_files: [],
    is_rebase_in_progress: false,
    is_target_remote: false,
    merges: [],
    ...overrides,
  }) as unknown as RepoBranchStatus;

const attempt = { id: 'attempt-1', branch: 'lr/1234-fix' } as Workspace;

const diff = (path: string, additions: number) =>
  ({ newPath: path, additions, deletions: 0, repoId: 'repo-1' }) as Diff;

interface Props {
  branchStatus?: RepoBranchStatus[];
  isAttemptRunning?: boolean;
  repoDiffStats?: Diff[];
}

let queryClient = makeQueryClient();
/** The branch status re-read each action waits for; settled by the test. */
let refetch: ReturnType<typeof pending>;
let refetchSpy: ReturnType<typeof vi.fn>;

const element = (props: Props) => (
  <GitOperations
    selectedAttempt={attempt}
    branchStatus={props.branchStatus ?? [status()]}
    isAttemptRunning={props.isAttemptRunning ?? false}
    selectedBranch="main"
    repoDiffStats={props.repoDiffStats ?? []}
  />
);

const setup = (props: Props = {}) => {
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
  const result = render(element(props), { wrapper });
  return { ...result, update: (next: Props) => result.rerender(element(next)) };
};

const button = (label: string) =>
  screen.queryByRole('button', { name: label }) as HTMLButtonElement | null;
const rebaseButton = (label = 'git.states.rebase') => button(label);
const mergeButton = (label = 'git.states.merge') => button(label);

let rebaseRequest: ReturnType<typeof pending>;
let mergeRequest: ReturnType<typeof pending>;

beforeEach(() => {
  queryClient = makeQueryClient();
  refetch = pending();
  refetchSpy = vi.fn(() => refetch.promise);
  queryClient.refetchQueries = refetchSpy as never;

  rebaseRequest = pending();
  mergeRequest = pending();
  git.rebase.mockReset().mockImplementation(() => rebaseRequest.promise);
  git.merge.mockReset().mockImplementation(() => mergeRequest.promise);
  git.changeTargetBranch.mockReset().mockResolvedValue(undefined);
  showTargetDialog.mockReset().mockResolvedValue({ action: 'canceled' });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('GitOperations rebase', () => {
  it('shows how far behind the branch is on the button itself', () => {
    setup();
    const btn = rebaseButton()!;
    expect(btn.disabled).toBe(false);
    expect(btn.textContent).toContain('git.count.behind:3');
    expect(btn.getAttribute('aria-description')).toBe('git.hint.rebase:3');
  });

  it('rebases onto the target in one click, with no dialog', async () => {
    setup();
    fireEvent.click(rebaseButton()!);
    await waitFor(() => expect(git.rebase).toHaveBeenCalled());

    expect(git.rebase).toHaveBeenCalledWith({
      repoId: 'repo-1',
      newBaseBranch: 'main',
      oldBaseBranch: 'main',
    });
    expect(showTargetDialog).not.toHaveBeenCalled();
  });

  it('says it is rebasing until the request and the fresh status are both in', async () => {
    setup();
    fireEvent.click(rebaseButton()!);
    await waitFor(() => expect(git.rebase).toHaveBeenCalled());

    // Both where the eye is (the status) and on the button, which is locked.
    expect(screen.getAllByText('git.states.rebasing').length).toBeGreaterThan(
      1
    );
    expect(rebaseButton('git.states.rebasing')!.disabled).toBe(true);
    expect(rebaseButton('git.states.rebasing')!.textContent).not.toContain(
      'git.count'
    );

    // The rebase is done, but the counts on screen are still the old ones.
    await act(async () => rebaseRequest.settle.resolve());
    expect(refetchSpy).toHaveBeenCalledWith({
      queryKey: ['branchStatus', 'attempt-1'],
    });
    expect(rebaseButton('git.states.rebasing')).not.toBeNull();
    expect(rebaseButton('git.states.rebased')).toBeNull();

    await act(async () => refetch.settle.resolve());
    expect(rebaseButton('git.states.rebased')).not.toBeNull();
  });

  it('confirms a finished rebase, then shows the fresh state', async () => {
    const { update } = setup();
    fireEvent.click(rebaseButton()!);
    await waitFor(() => expect(git.rebase).toHaveBeenCalled());

    vi.useFakeTimers();
    await act(async () => {
      rebaseRequest.settle.resolve();
      refetch.settle.resolve();
    });
    update({ branchStatus: [status({ commits_behind: 0 })] });

    expect(rebaseButton('git.states.rebased')!.disabled).toBe(true);
    expect(screen.queryByText('git.states.rebasing')).toBeNull();

    act(() => {
      vi.advanceTimersByTime(2100);
    });

    expect(rebaseButton('git.states.rebased')).toBeNull();
    expect(rebaseButton()!.disabled).toBe(true);
    expect(rebaseButton()!.getAttribute('aria-description')).toBe(
      'git.blocked.upToDate'
    );
  });

  it('claims no success when the rebase fails', async () => {
    setup();
    fireEvent.click(rebaseButton()!);
    await waitFor(() => expect(git.rebase).toHaveBeenCalled());

    await act(async () =>
      rebaseRequest.settle.reject({ success: false, message: 'conflict' })
    );

    expect(rebaseButton('git.states.rebased')).toBeNull();
    expect(screen.queryByText('git.states.rebasing')).toBeNull();
    expect(rebaseButton()).not.toBeNull();
  });

  it('is disabled when already up to date', () => {
    setup({ branchStatus: [status({ commits_behind: 0 })] });
    const btn = rebaseButton()!;
    expect(btn.disabled).toBe(true);
    expect(btn.textContent).not.toContain('git.count');
    expect(btn.getAttribute('aria-description')).toBe('git.blocked.upToDate');
  });

  it('is disabled by uncommitted changes, and says how many', () => {
    setup({ branchStatus: [status({ uncommitted_count: 4 })] });
    expect(rebaseButton()!.disabled).toBe(true);
    expect(rebaseButton()!.getAttribute('aria-description')).toBe(
      'git.blocked.uncommitted:4'
    );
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
    expect(rebaseButton()!.getAttribute('aria-description')).toBe(
      'git.blocked.agentRunning'
    );
  });
});

describe('GitOperations merge', () => {
  const ready = () => status({ commits_behind: 0 });

  it('shows how many commits it would merge on the button', () => {
    setup({ branchStatus: [ready()] });
    const btn = mergeButton()!;
    expect(btn.disabled).toBe(false);
    expect(btn.textContent).toContain('git.count.ahead:2');
    expect(btn.getAttribute('aria-description')).toBe('git.hint.merge:2');
  });

  it('is disabled while the target has commits the branch lacks', () => {
    // The server refuses this merge; the button should not offer it.
    setup();
    expect(mergeButton()!.disabled).toBe(true);
    expect(mergeButton()!.getAttribute('aria-description')).toBe(
      'git.blocked.behind:3'
    );
  });

  it('is disabled by uncommitted changes the merge would leave behind', () => {
    setup({
      branchStatus: [status({ commits_behind: 0, uncommitted_count: 1 })],
    });
    expect(mergeButton()!.disabled).toBe(true);
    expect(mergeButton()!.getAttribute('aria-description')).toBe(
      'git.blocked.uncommitted:1'
    );
  });

  it('is disabled with nothing to merge', () => {
    setup({ branchStatus: [status({ commits_ahead: 0, commits_behind: 0 })] });
    expect(mergeButton()!.disabled).toBe(true);
    expect(mergeButton()!.textContent).not.toContain('git.count');
  });

  it('waits for fresh status before saying merged, and stays locked', async () => {
    setup({ branchStatus: [ready()] });
    fireEvent.click(mergeButton()!);
    await waitFor(() => expect(git.merge).toHaveBeenCalled());
    expect(mergeButton('git.states.merging')!.disabled).toBe(true);

    await act(async () => mergeRequest.settle.resolve());
    expect(mergeButton('git.states.merging')).not.toBeNull();

    await act(async () => refetch.settle.resolve());
    // Still the stale "2 ahead" from the props, yet not clickable again.
    expect(mergeButton('git.states.merged')!.disabled).toBe(true);
  });
});

describe('GitOperations target branch dialog', () => {
  const gear = () => button('branches.changeTarget.dialog.title')!;

  it('offers to rebase onto the new branch, and does it with one request', async () => {
    showTargetDialog.mockResolvedValue({
      action: 'confirmed',
      branchName: 'dev',
      rebase: true,
    });
    setup({ branchStatus: [status({ commits_behind: 0 })] });

    fireEvent.click(gear());
    await waitFor(() => expect(git.rebase).toHaveBeenCalled());

    expect(showTargetDialog.mock.calls[0][0]).toMatchObject({
      offerRebase: true,
    });
    expect(git.rebase).toHaveBeenCalledWith({
      repoId: 'repo-1',
      newBaseBranch: 'dev',
      oldBaseBranch: 'main',
    });
    expect(git.changeTargetBranch).not.toHaveBeenCalled();
  });

  it('just changes the target when rebase is not asked for', async () => {
    showTargetDialog.mockResolvedValue({
      action: 'confirmed',
      branchName: 'dev',
      rebase: false,
    });
    setup();

    fireEvent.click(gear());
    await waitFor(() => expect(git.changeTargetBranch).toHaveBeenCalled());
    expect(git.changeTargetBranch).toHaveBeenCalledWith({
      newTargetBranch: 'dev',
      repoId: 'repo-1',
    });
    expect(git.rebase).not.toHaveBeenCalled();
  });

  it('does not offer a rebase the server would refuse', async () => {
    setup({ branchStatus: [status({ uncommitted_count: 2 })] });
    fireEvent.click(gear());
    await waitFor(() => expect(showTargetDialog).toHaveBeenCalled());
    expect(showTargetDialog.mock.calls[0][0]).toMatchObject({
      offerRebase: false,
    });
  });
});

describe('GitOperations status freshness', () => {
  it('re-reads branch status once the diff settles after an edit', () => {
    vi.useFakeTimers();
    const { update } = setup({ repoDiffStats: [diff('a.ts', 1)] });
    expect(refetchSpy).not.toHaveBeenCalled();

    update({ repoDiffStats: [diff('a.ts', 2)] });
    act(() => vi.advanceTimersByTime(200));
    update({ repoDiffStats: [diff('a.ts', 3)] });
    act(() => vi.advanceTimersByTime(400));
    expect(refetchSpy).not.toHaveBeenCalled();

    act(() => vi.advanceTimersByTime(200));
    expect(refetchSpy).toHaveBeenCalledTimes(1);
  });

  it('leaves the poll alone while the agent is editing', () => {
    vi.useFakeTimers();
    const { update } = setup({
      isAttemptRunning: true,
      repoDiffStats: [diff('a.ts', 1)],
    });
    update({ isAttemptRunning: true, repoDiffStats: [diff('a.ts', 2)] });
    act(() => vi.advanceTimersByTime(1000));
    expect(refetchSpy).not.toHaveBeenCalled();
  });

  it('re-reads branch status when the agent finishes', () => {
    const { update } = setup({ isAttemptRunning: true });
    expect(refetchSpy).not.toHaveBeenCalled();
    update({ isAttemptRunning: false });
    expect(refetchSpy).toHaveBeenCalledTimes(1);
  });
});
