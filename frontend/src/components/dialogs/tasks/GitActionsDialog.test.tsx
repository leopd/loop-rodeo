import { act, cleanup, render, screen } from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Merge, RepoBranchStatus } from 'shared/types';
import { makeTask } from '@/test/fixtures';

const state = vi.hoisted(() => ({
  attempt: { id: 'a1', session: { id: 's1' } } as
    { id: string; session?: { id: string } } | undefined,
  branchStatus: [] as RepoBranchStatus[],
  selectedRepoId: null as string | null,
  gitError: null as string | null,
  gitOpsProps: vi.fn(),
}));

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({
    t: (key: string, opts?: { number?: string | number }) =>
      opts?.number !== undefined ? `${key}:${opts.number}` : key,
  }),
}));
vi.mock('@/hooks/useTaskAttempt', () => ({
  useTaskAttemptWithSession: () => ({ data: state.attempt }),
}));
vi.mock('@/hooks', () => ({
  useBranchStatus: () => ({ data: state.branchStatus, error: null }),
  useAttemptExecution: () => ({ isAttemptRunning: false }),
}));
vi.mock('@/hooks/useAttemptRepo', () => ({
  useAttemptRepo: () => ({
    repos: [{ id: 'r1' }, { id: 'r2' }],
    selectedRepoId: state.selectedRepoId,
  }),
}));
vi.mock('@/contexts/ExecutionProcessesContext', () => ({
  ExecutionProcessesProvider: ({ children }: { children: ReactNode }) => (
    <>{children}</>
  ),
}));
vi.mock('@/contexts/GitOperationsContext', () => ({
  GitOperationsProvider: ({ children }: { children: ReactNode }) => (
    <>{children}</>
  ),
  useGitOperationsError: () => ({ error: state.gitError }),
}));
vi.mock('@/components/tasks/Toolbar/GitOperations', () => ({
  default: (props: { selectedBranch: string | null }) => {
    state.gitOpsProps(props);
    return <div>git operations</div>;
  },
}));

import { GitActionsDialog } from './GitActionsDialog';

const status = (
  repo_id: string,
  overrides: Partial<RepoBranchStatus> = {}
): RepoBranchStatus =>
  ({
    repo_id,
    target_branch_name: `${repo_id}-main`,
    merges: [],
    ...overrides,
  }) as RepoBranchStatus;

const mergedPr = (number: number, status: string, url = 'https://pr/1') =>
  ({
    type: 'pr',
    pr_info: { number: BigInt(number), url, status },
  }) as Merge;

const show = async (withTask = true) => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  await act(async () => {
    void GitActionsDialog.show({
      attemptId: 'a1',
      task: withTask ? makeTask() : undefined,
    });
  });
  await screen.findByText('git.actions.title');
};

beforeEach(() => {
  state.attempt = { id: 'a1', session: { id: 's1' } };
  state.branchStatus = [status('r1'), status('r2')];
  state.selectedRepoId = null;
  state.gitError = null;
  state.gitOpsProps.mockReset();
});

afterEach(async () => {
  await act(async () => GitActionsDialog.remove());
  cleanup();
});

describe('GitActionsDialog', () => {
  it('shows a loader until both the attempt and the task are known', async () => {
    await show(false);
    expect(screen.queryByText('git operations')).toBeNull();
  });

  it('targets the first repo when none is selected', async () => {
    await show();
    expect(screen.getByText('git operations')).toBeTruthy();
    expect(state.gitOpsProps).toHaveBeenLastCalledWith(
      expect.objectContaining({ selectedBranch: 'r1-main' })
    );
  });

  it('targets the selected repo', async () => {
    state.selectedRepoId = 'r2';
    await show();
    expect(state.gitOpsProps).toHaveBeenLastCalledWith(
      expect.objectContaining({ selectedBranch: 'r2-main' })
    );
  });

  it("links the selected repo's merged PR", async () => {
    state.selectedRepoId = 'r2';
    state.branchStatus = [
      status('r1', { merges: [mergedPr(1, 'merged', 'https://pr/r1')] }),
      status('r2', {
        merges: [
          mergedPr(7, 'open', 'https://pr/open'),
          mergedPr(8, 'merged', 'https://pr/8'),
        ],
      }),
    ] as RepoBranchStatus[];
    await show();
    expect(screen.getByText('git.actions.prMerged:8')).toBeTruthy();
    const link = screen.getByRole('link');
    expect(link.getAttribute('href')).toBe('https://pr/8');
    expect(link.getAttribute('target')).toBe('_blank');
  });

  it('shows no PR line when nothing is merged', async () => {
    state.branchStatus = [
      status('r1', { merges: [mergedPr(7, 'open')] }),
    ] as RepoBranchStatus[];
    await show();
    expect(screen.queryByText(/git\.actions\.prMerged/)).toBeNull();
  });

  it('shows the last git operation error', async () => {
    state.gitError = 'merge conflict';
    await show();
    expect(screen.getByText('merge conflict')).toBeTruthy();
  });
});
