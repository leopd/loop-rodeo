import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { BaseCodingAgent, type Workspace } from 'shared/types';
import { makeQueryClient } from '@/test/render';
import { useAttemptCreation } from './useAttemptCreation';

const fetchMock = vi.fn();

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

describe('useAttemptCreation', () => {
  it('creates the attempt and puts it first in the cached list', async () => {
    fetchMock.mockResolvedValue(
      new Response(JSON.stringify({ success: true, data: { id: 'new' } }))
    );
    const client = makeQueryClient();
    client.setQueryData(['taskAttempts', 't1'], [{ id: 'old' }]);
    const invalidate = vi.spyOn(client, 'invalidateQueries');
    const onSuccess = vi.fn();
    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(QueryClientProvider, { client }, children);
    const { result } = renderHook(
      () => useAttemptCreation({ taskId: 't1', onSuccess }),
      { wrapper }
    );

    const profile = { executor: BaseCodingAgent.CODEX, variant: null };
    const repos = [{ repo_id: 'r1', target_branch: 'main' }];
    await act(() => result.current.createAttempt({ profile, repos }));

    expect(fetchMock.mock.calls[0][0]).toBe('/api/task-attempts');
    expect(JSON.parse(fetchMock.mock.calls[0][1].body)).toEqual({
      task_id: 't1',
      executor_profile_id: profile,
      repos,
    });
    expect(
      client.getQueryData<Workspace[]>(['taskAttempts', 't1'])!.map((w) => w.id)
    ).toEqual(['new', 'old']);
    expect(invalidate).toHaveBeenCalledWith({
      queryKey: ['workspace-summaries'],
    });
    expect(onSuccess).toHaveBeenCalledWith({ id: 'new' });
    expect(result.current.isCreating).toBe(false);
  });

  it('exposes a failure', async () => {
    fetchMock.mockResolvedValue(
      new Response(JSON.stringify({ success: false, message: 'no repos' }), {
        status: 400,
      })
    );
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(
        QueryClientProvider,
        { client: makeQueryClient() },
        children
      );
    const { result } = renderHook(() => useAttemptCreation({ taskId: 't1' }), {
      wrapper,
    });
    await act(async () => {
      await result.current
        .createAttempt({
          profile: { executor: BaseCodingAgent.CODEX, variant: null },
          repos: [],
        })
        .catch(() => {});
    });
    await vi.waitFor(() =>
      expect(result.current.error?.message).toBe('no repos')
    );
  });
});
