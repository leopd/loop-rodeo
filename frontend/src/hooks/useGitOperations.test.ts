/**
 * `useGitOperations` with the real rebase / merge / push / force-push /
 * change-target-branch hooks and the real error context underneath; only
 * `fetch` and the force-push dialog are faked. Checks which failures reach
 * the shared error banner, and what each success refreshes.
 */
import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { makeQueryClient } from '@/test/render';
import {
  GitOperationsProvider,
  useGitOperationsError,
} from '@/contexts/GitOperationsContext';
import { ForcePushDialog } from '@/components/dialogs/git/ForcePushDialog';
import { useGitOperations } from './useGitOperations';

vi.mock('@/components/dialogs/git/ForcePushDialog', () => ({
  ForcePushDialog: { show: vi.fn() },
}));

const fetchMock = vi.fn();

const envelope = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
  vi.mocked(ForcePushDialog.show).mockReset();
});

function mount(attemptId: string | undefined) {
  const queryClient = makeQueryClient();
  const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(
      QueryClientProvider,
      { client: queryClient },
      createElement(GitOperationsProvider, { attemptId, children })
    );
  const hook = renderHook(
    () => ({
      git: useGitOperations(attemptId, 'r1'),
      error: useGitOperationsError(),
    }),
    { wrapper }
  );
  const invalidatedKeys = () =>
    invalidate.mock.calls.map(([filters]) => filters?.queryKey);
  return { ...hook, invalidatedKeys };
}

const sent = () =>
  fetchMock.mock.calls.map(([url, init]) => [
    url,
    JSON.parse((init as RequestInit).body as string),
  ]);

describe('useGitOperations', () => {
  it('rebases, refreshes branch data and clears a previous error', async () => {
    fetchMock.mockResolvedValue(envelope({ success: true, data: null }));
    const { result, invalidatedKeys } = mount('a1');
    act(() => result.current.error.setError('old error'));

    await act(() =>
      result.current.git.actions.rebase({
        repoId: 'r1',
        newBaseBranch: 'main',
      })
    );

    expect(sent()).toEqual([
      [
        '/api/task-attempts/a1/rebase',
        { repo_id: 'r1', old_base_branch: null, new_base_branch: 'main' },
      ],
    ]);
    expect(result.current.error.error).toBeNull();
    expect(invalidatedKeys()).toEqual(
      expect.arrayContaining([
        ['branchStatus', 'a1'],
        ['taskAttempt', 'a1'],
        ['attemptRepo', 'a1'],
        ['repoBranches', 'r1'],
      ])
    );
  });

  it('leaves rebase conflicts to the conflict UI, not the error banner', async () => {
    fetchMock.mockResolvedValue(
      envelope({
        success: false,
        message: 'Merge conflicts',
        error_data: { type: 'merge_conflicts', message: 'x', op: 'rebase' },
      })
    );
    const { result, invalidatedKeys } = mount('a1');

    await act(async () => {
      await expect(
        result.current.git.actions.rebase({ repoId: 'r1' })
      ).rejects.toMatchObject({ success: false });
    });

    expect(result.current.error.error).toBeNull();
    // Branch status is re-read so the rebase-in-progress state shows.
    expect(invalidatedKeys()).toContainEqual(['branchStatus', 'a1']);
  });

  it('shows any other rebase failure', async () => {
    fetchMock.mockResolvedValue(
      envelope({ success: false, message: 'Branch not found' })
    );
    const { result } = mount('a1');
    await act(async () => {
      await result.current.git.actions.rebase({ repoId: 'r1' }).catch(() => {});
    });
    expect(result.current.error.error).toBe('Branch not found');
  });

  it('shows a merge failure', async () => {
    fetchMock.mockResolvedValue(
      envelope({ success: false, message: 'Uncommitted changes' }, 409)
    );
    const { result } = mount('a1');
    await act(async () => {
      await result.current.git.actions.merge({ repoId: 'r1' }).catch(() => {});
    });
    expect(sent()).toEqual([
      ['/api/task-attempts/a1/merge', { repo_id: 'r1' }],
    ]);
    expect(result.current.error.error).toBe('Uncommitted changes');
  });

  it('merging refreshes branch status and every branch list', async () => {
    fetchMock.mockResolvedValue(envelope({ success: true, data: null }));
    const { result, invalidatedKeys } = mount('a1');
    await act(() => result.current.git.actions.merge({ repoId: 'r1' }));
    expect(invalidatedKeys()).toEqual(
      expect.arrayContaining([['branchStatus', 'a1'], ['repoBranches']])
    );
  });

  it('asks before force-pushing when a push is rejected', async () => {
    fetchMock.mockResolvedValue(
      envelope({
        success: false,
        message: 'Force push required',
        error_data: { type: 'force_push_required' },
      })
    );
    const { result } = mount('a1');
    await act(async () => {
      await result.current.git.actions.push({ repo_id: 'r1' }).catch(() => {});
    });

    expect(ForcePushDialog.show).toHaveBeenCalledWith({
      attemptId: 'a1',
      repoId: 'r1',
    });
    expect(result.current.error.error).toBeNull();
  });

  it('shows any other push failure', async () => {
    fetchMock.mockResolvedValue(
      envelope({ success: false, message: 'No remote' }, 400)
    );
    const { result } = mount('a1');
    await act(async () => {
      await result.current.git.actions.push({ repo_id: 'r1' }).catch(() => {});
    });
    expect(ForcePushDialog.show).not.toHaveBeenCalled();
    expect(result.current.error.error).toBe('No remote');
  });

  it('pushes and force-pushes to their own endpoints', async () => {
    fetchMock.mockImplementation(async () =>
      envelope({ success: true, data: null })
    );
    const { result, invalidatedKeys } = mount('a1');
    await act(() => result.current.git.actions.push({ repo_id: 'r1' }));
    await act(() => result.current.git.actions.forcePush({ repo_id: 'r1' }));
    expect(sent()).toEqual([
      ['/api/task-attempts/a1/push', { repo_id: 'r1' }],
      ['/api/task-attempts/a1/push/force', { repo_id: 'r1' }],
    ]);
    expect(invalidatedKeys()).toContainEqual(['branchStatus', 'a1']);
  });

  it('shows a force-push failure, with a fallback message', async () => {
    fetchMock.mockResolvedValue(envelope({ success: false }));
    const { result } = mount('a1');
    await act(async () => {
      await result.current.git.actions
        .forcePush({ repo_id: 'r1' })
        .catch(() => {});
    });
    expect(result.current.error.error).toBe('Force push failed');
  });

  it('changes the target branch and refreshes what shows it', async () => {
    fetchMock.mockResolvedValue(
      envelope({
        success: true,
        data: { repo_id: 'r1', new_target_branch: 'dev', status: [0, 0] },
      })
    );
    const { result, invalidatedKeys } = mount('a1');
    await act(() =>
      result.current.git.actions.changeTargetBranch({
        repoId: 'r1',
        newTargetBranch: 'dev',
      })
    );
    expect(sent()).toEqual([
      [
        '/api/task-attempts/a1/change-target-branch',
        { repo_id: 'r1', new_target_branch: 'dev' },
      ],
    ]);
    expect(invalidatedKeys()).toEqual(
      expect.arrayContaining([
        ['branchStatus', 'a1'],
        ['taskAttempt', 'a1'],
        ['attemptRepo', 'a1'],
        ['repoBranches', 'r1'],
      ])
    );
  });

  it('shows a change-target-branch failure', async () => {
    fetchMock.mockResolvedValue(
      envelope({ success: false, message: 'No such branch' }, 400)
    );
    const { result } = mount('a1');
    await act(async () => {
      await result.current.git.actions
        .changeTargetBranch({ repoId: 'r1', newTargetBranch: 'x' })
        .catch(() => {});
    });
    expect(result.current.error.error).toBe('No such branch');
  });

  it('reports loading while an operation is in flight', async () => {
    let release!: (r: Response) => void;
    fetchMock.mockReturnValue(new Promise<Response>((r) => (release = r)));
    const { result } = mount('a1');
    expect(result.current.git.isAnyLoading).toBe(false);

    let pending!: Promise<void>;
    act(() => {
      pending = result.current.git.actions.merge({ repoId: 'r1' });
    });
    await waitFor(() =>
      expect(result.current.git.states.mergePending).toBe(true)
    );
    expect(result.current.git.isAnyLoading).toBe(true);

    await act(async () => {
      release(envelope({ success: true, data: null }));
      await pending;
    });
    await waitFor(() => expect(result.current.git.isAnyLoading).toBe(false));
  });

  it('does nothing without an attempt, except refuse to change target', async () => {
    const { result } = mount(undefined);
    await act(() => result.current.git.actions.merge({ repoId: 'r1' }));
    await act(() => result.current.git.actions.push({ repo_id: 'r1' }));
    await act(() => result.current.git.actions.rebase({ repoId: 'r1' }));
    await act(async () => {
      await expect(
        result.current.git.actions.changeTargetBranch({
          repoId: 'r1',
          newTargetBranch: 'x',
        })
      ).rejects.toThrow('Attempt id is not set');
    });
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
