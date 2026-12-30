import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import type { RepoBranchStatus } from 'shared/types';
import { useBranchStatus } from './useBranchStatus';

const fetchMock = vi.fn();

beforeEach(() => vi.stubGlobal('fetch', fetchMock));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

const status = (conflicted: string[]) =>
  [
    {
      repo_id: 'r1',
      repo_name: 'repo',
      is_rebase_in_progress: conflicted.length > 0,
      conflicted_files: conflicted,
    },
  ] as unknown as RepoBranchStatus[];

describe('useBranchStatus', () => {
  it('refetches on mount instead of showing a cached conflict', async () => {
    // Same long staleTime as the app's QueryClient (main.tsx).
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false, staleTime: 5 * 60 * 1000 } },
    });
    // Left over from when the attempt was last open, mid-conflict.
    client.setQueryData(['branchStatus', 'a1'], status(['a.txt']));
    fetchMock.mockResolvedValue(
      new Response(JSON.stringify({ success: true, data: status([]) }))
    );

    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(QueryClientProvider, { client }, children);
    const { result } = renderHook(() => useBranchStatus('a1'), { wrapper });

    // Well before the 5s poll interval.
    await waitFor(
      () => expect(result.current.data?.[0].conflicted_files).toEqual([]),
      { timeout: 1000 }
    );
    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/task-attempts/a1/branch-status'
    );
  });
});
