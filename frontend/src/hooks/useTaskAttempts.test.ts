import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { makeQueryClient } from '@/test/render';
import {
  useTaskAttempts,
  useTaskAttemptsWithSessions,
} from './useTaskAttempts';

const fetchMock = vi.fn();
const ok = (data: unknown) =>
  new Response(JSON.stringify({ success: true, data }));

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  fetchMock.mockImplementation(async (url: string) => {
    if (url.startsWith('/api/task-attempts?')) {
      return ok([{ id: 'a2' }, { id: 'a1' }]);
    }
    const ws = new URL(url, 'http://x').searchParams.get('workspace_id');
    return ok(ws === 'a2' ? [{ id: 's-latest' }, { id: 's-old' }] : []);
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

const wrapper = ({ children }: { children: ReactNode }) =>
  createElement(QueryClientProvider, { client: makeQueryClient() }, children);

describe('useTaskAttempts', () => {
  it('lists the task’s attempts', async () => {
    const { result } = renderHook(() => useTaskAttempts('t1'), { wrapper });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual([{ id: 'a2' }, { id: 'a1' }]);
    expect(fetchMock.mock.calls[0][0]).toBe('/api/task-attempts?task_id=t1');
  });

  it('fetches nothing without a task or when disabled', () => {
    renderHook(() => useTaskAttempts(undefined), { wrapper });
    renderHook(() => useTaskAttemptsWithSessions('t1', { enabled: false }), {
      wrapper,
    });
    expect(fetchMock).not.toHaveBeenCalled();
  });
});

describe('useTaskAttemptsWithSessions', () => {
  it('attaches each attempt’s latest session', async () => {
    const { result } = renderHook(() => useTaskAttemptsWithSessions('t1'), {
      wrapper,
    });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual([
      { id: 'a2', session: { id: 's-latest' } },
      { id: 'a1', session: undefined },
    ]);
  });
});
