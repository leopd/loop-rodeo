import { afterEach, describe, expect, it, vi } from 'vitest';
import { createElement, type ReactNode } from 'react';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';

const getBackgroundProcesses = vi.fn();
const stopBackgroundProcesses = vi.fn();
vi.mock('@/lib/api', () => ({
  attemptsApi: {
    getBackgroundProcesses: (id: string) => getBackgroundProcesses(id),
    stopBackgroundProcesses: (id: string) => stopBackgroundProcesses(id),
  },
}));

import { useBackgroundProcesses } from './useBackgroundProcesses';

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const wrapper = ({ children }: { children: ReactNode }) =>
  createElement(
    QueryClientProvider,
    {
      client: new QueryClient({
        defaultOptions: { queries: { retry: false } },
      }),
    },
    children
  );

describe('useBackgroundProcesses', () => {
  it('does not ask without a workspace', () => {
    const { result } = renderHook(() => useBackgroundProcesses(undefined), {
      wrapper,
    });
    expect(getBackgroundProcesses).not.toHaveBeenCalled();
    expect(result.current.processes).toEqual([]);
  });

  it('reports what the server reports, and refreshes after a stop', async () => {
    getBackgroundProcesses.mockResolvedValueOnce({
      processes: [{ pid: 1, command: 'sleep 99' }],
      stopping: false,
    });
    getBackgroundProcesses.mockResolvedValue({ processes: [], stopping: true });
    stopBackgroundProcesses.mockResolvedValue(undefined);

    const { result } = renderHook(() => useBackgroundProcesses('ws-1'), {
      wrapper,
    });
    await waitFor(() => expect(result.current.processes).toHaveLength(1));
    expect(getBackgroundProcesses).toHaveBeenCalledWith('ws-1');

    act(() => result.current.stop());
    await waitFor(() =>
      expect(stopBackgroundProcesses).toHaveBeenCalledWith('ws-1')
    );
    await waitFor(() => expect(result.current.processes).toHaveLength(0));
    expect(result.current.stopping).toBe(true);
  });
});
