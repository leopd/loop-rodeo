import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import type { ExecutionProcess } from 'shared/types';
import { ExecutionProcessesProvider } from './ExecutionProcessesContext';
import { RetryUiProvider, useRetryUi } from './RetryUiContext';

// Only the stream is stubbed; the real ExecutionProcessesProvider feeds the
// retry context.
const stream = vi.hoisted(() => ({ ids: [] as string[] }));
vi.mock('@/hooks/useExecutionProcesses', () => ({
  useExecutionProcesses: () => ({
    executionProcesses: stream.ids.map(
      (id) => ({ id, dropped: id.startsWith('dropped') }) as ExecutionProcess
    ),
    executionProcessesById: {},
    isAttemptRunning: false,
    isLoading: false,
    isConnected: true,
    error: null,
  }),
}));

afterEach(cleanup);

function setup() {
  return renderHook(() => useRetryUi(), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <ExecutionProcessesProvider attemptId="a1" sessionId="s1">
        <RetryUiProvider>{children}</RetryUiProvider>
      </ExecutionProcessesProvider>
    ),
  }).result;
}

describe('RetryUiProvider', () => {
  it('orders processes as the stream lists them, dropped ones included', () => {
    stream.ids = ['p1', 'dropped-1', 'p2'];
    expect(setup().current.processOrder).toEqual({
      p1: 0,
      'dropped-1': 1,
      p2: 2,
    });
  });

  it('greys out only the processes after the one being retried', () => {
    stream.ids = ['p1', 'p2', 'p3'];
    const r = setup();
    expect(r.current.isProcessGreyed('p3')).toBe(false);

    act(() => r.current.setActiveRetryProcessId('p2'));
    expect(r.current.activeRetryProcessId).toBe('p2');
    expect(
      ['p1', 'p2', 'p3'].map((id) => r.current.isProcessGreyed(id))
    ).toEqual([false, false, true]);
    expect(r.current.isProcessGreyed(undefined)).toBe(false);

    act(() => r.current.setActiveRetryProcessId(null));
    expect(r.current.isProcessGreyed('p3')).toBe(false);
  });

  it('is inert outside the provider', () => {
    const r = renderHook(() => useRetryUi()).result;
    expect(r.current.activeRetryProcessId).toBeNull();
    expect(r.current.processOrder).toEqual({});
    expect(r.current.isProcessGreyed('p1')).toBe(false);
    expect(() => r.current.setActiveRetryProcessId('p1')).not.toThrow();
  });
});
