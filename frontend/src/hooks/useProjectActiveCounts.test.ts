import { createElement, type ReactNode } from 'react';
import { renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { describe, expect, it, vi } from 'vitest';

const mocks = vi.hoisted(() => ({ activeCounts: vi.fn() }));

vi.mock('@/lib/api', () => ({
  projectsApi: { activeCounts: mocks.activeCounts },
}));

import { makeQueryClient } from '@/test/render';
import {
  toActiveCountMap,
  useProjectActiveCounts,
} from './useProjectActiveCounts';

describe('toActiveCountMap', () => {
  it('keys counts by project id', () => {
    expect(
      toActiveCountMap([
        { project_id: 'a', active_tasks: 2 },
        { project_id: 'b', active_tasks: 1 },
      ])
    ).toEqual({ a: 2, b: 1 });
  });

  it('is empty before the counts load', () => {
    expect(toActiveCountMap(undefined)).toEqual({});
  });
});

describe('useProjectActiveCounts', () => {
  it('returns the fetched counts by project id', async () => {
    mocks.activeCounts.mockResolvedValue([
      { project_id: 'a', active_tasks: 3 },
    ]);
    const client = makeQueryClient();
    const wrapper = ({ children }: { children: ReactNode }) =>
      createElement(QueryClientProvider, { client }, children);

    const { result } = renderHook(() => useProjectActiveCounts(), { wrapper });

    expect(result.current).toEqual({});
    await waitFor(() => expect(result.current).toEqual({ a: 3 }));
  });
});
