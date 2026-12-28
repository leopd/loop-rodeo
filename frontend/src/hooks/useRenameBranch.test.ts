import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import type { Workspace } from 'shared/types';
import { makeQueryClient } from '@/test/render';
import { useRenameBranch } from './useRenameBranch';

const fetchMock = vi.fn();

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

function mount(attemptId: string | undefined) {
  const client = makeQueryClient();
  client.setQueryData(['attempt', 'a1'], { id: 'a1', branch: 'old' });
  const invalidate = vi.spyOn(client, 'invalidateQueries');
  const onSuccess = vi.fn();
  const onError = vi.fn();
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
  const hook = renderHook(
    () => useRenameBranch(attemptId, onSuccess, onError),
    { wrapper }
  );
  const cachedBranch = () =>
    client.getQueryData<Workspace>(['attempt', 'a1'])?.branch;
  const keys = () => invalidate.mock.calls.map(([f]) => f?.queryKey);
  return { ...hook, cachedBranch, keys, onSuccess, onError };
}

describe('useRenameBranch', () => {
  it('shows the new name at once, then confirms it', async () => {
    let release!: (r: Response) => void;
    fetchMock.mockReturnValue(new Promise<Response>((r) => (release = r)));
    const { result, cachedBranch, keys, onSuccess } = mount('a1');

    let done!: Promise<unknown>;
    act(() => {
      done = result.current.mutateAsync('feature/new');
    });
    await vi.waitFor(() => expect(cachedBranch()).toBe('feature/new'));

    await act(async () => {
      release(
        new Response(
          JSON.stringify({ success: true, data: { branch: 'feature/new' } })
        )
      );
      await done;
    });
    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/task-attempts/a1/rename-branch'
    );
    expect(JSON.parse(fetchMock.mock.calls[0][1].body)).toEqual({
      new_branch_name: 'feature/new',
    });
    expect(onSuccess).toHaveBeenCalledWith('feature/new');
    expect(keys()).toEqual(
      expect.arrayContaining([
        ['taskAttempt', 'a1'],
        ['attempt', 'a1'],
        ['attemptBranch', 'a1'],
        ['branchStatus', 'a1'],
        ['taskAttempts'],
      ])
    );
  });

  it('puts the old name back when the rename fails', async () => {
    fetchMock.mockResolvedValue(
      new Response(
        JSON.stringify({ success: false, message: 'branch exists' }),
        { status: 409 }
      )
    );
    const { result, cachedBranch, onError } = mount('a1');
    await act(async () => {
      await result.current.mutateAsync('taken').catch(() => {});
    });
    expect(cachedBranch()).toBe('old');
    expect(onError).toHaveBeenCalledWith(
      expect.objectContaining({ message: 'branch exists' })
    );
  });

  it('refuses without an attempt', async () => {
    const { result, onError } = mount(undefined);
    await act(async () => {
      await result.current.mutateAsync('x').catch(() => {});
    });
    expect(fetchMock).not.toHaveBeenCalled();
    expect(onError).toHaveBeenCalledWith(
      expect.objectContaining({ message: 'Attempt id is not set' })
    );
  });
});
