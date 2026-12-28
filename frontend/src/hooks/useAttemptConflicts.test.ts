import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { makeQueryClient } from '@/test/render';
import { useAttemptConflicts } from './useAttemptConflicts';

const fetchMock = vi.fn();

beforeEach(() => vi.stubGlobal('fetch', fetchMock));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

function mount(attemptId?: string, repoId?: string) {
  const client = makeQueryClient();
  const invalidate = vi.spyOn(client, 'invalidateQueries');
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
  const hook = renderHook(() => useAttemptConflicts(attemptId, repoId), {
    wrapper,
  });
  return { ...hook, invalidate };
}

describe('useAttemptConflicts', () => {
  it('aborts the conflicted operation and refreshes branch status', async () => {
    fetchMock.mockResolvedValue(
      new Response(JSON.stringify({ success: true, data: null }))
    );
    const { result, invalidate } = mount('a1', 'r1');
    await result.current.abortConflicts();
    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/task-attempts/a1/conflicts/abort'
    );
    expect(JSON.parse(fetchMock.mock.calls[0][1].body)).toEqual({
      repo_id: 'r1',
    });
    expect(invalidate).toHaveBeenCalledWith({
      queryKey: ['branchStatus', 'a1'],
    });
  });

  it('does nothing without both an attempt and a repo', async () => {
    await mount('a1').result.current.abortConflicts();
    await mount(undefined, 'r1').result.current.abortConflicts();
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
