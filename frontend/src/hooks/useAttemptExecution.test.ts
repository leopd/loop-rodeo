import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import type { ExecutionProcess } from 'shared/types';
import { makeQueryClient } from '@/test/render';
import { useAttemptExecution } from './useAttemptExecution';

const ctx = vi.hoisted(() => ({
  value: {
    executionProcessesVisible: [] as unknown[],
    isAttemptRunningVisible: false,
    isLoading: false,
  },
}));
vi.mock('@/contexts/ExecutionProcessesContext', () => ({
  useExecutionProcessesContext: () => ctx.value,
}));

const fetchMock = vi.fn();
const ok = (data: unknown) =>
  new Response(JSON.stringify({ success: true, data }));

const proc = (id: string, run_reason: string) =>
  ({ id, run_reason, status: 'running' }) as unknown as ExecutionProcess;

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  ctx.value = {
    executionProcessesVisible: [],
    isAttemptRunningVisible: false,
    isLoading: false,
  };
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

function mount(attemptId?: string, taskId?: string) {
  const client = makeQueryClient();
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
  return renderHook(() => useAttemptExecution(attemptId, taskId), {
    wrapper,
  });
}

describe('useAttemptExecution', () => {
  it('is empty with no processes', () => {
    const { result } = mount('a1');
    expect(result.current.attemptData).toEqual({
      processes: [],
      runningProcessDetails: {},
    });
    expect(result.current.isLoading).toBe(false);
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it('fetches details for setup scripts only', async () => {
    const setup = proc('setup1', 'setupscript');
    const agent = proc('agent1', 'codingagent');
    ctx.value.executionProcessesVisible = [setup, agent];
    ctx.value.isAttemptRunningVisible = true;
    fetchMock.mockImplementation(async () =>
      ok({ ...setup, exit_code: null, detail: true })
    );

    const { result } = mount('a1');
    expect(result.current.isLoading).toBe(true);
    await waitFor(() => expect(result.current.isLoading).toBe(false));

    expect(fetchMock.mock.calls.map(([u]) => u)).toEqual([
      '/api/execution-processes/setup1',
    ]);
    expect(result.current.processes).toEqual([setup, agent]);
    expect(result.current.isAttemptRunning).toBe(true);
    expect(result.current.runningProcessDetails).toEqual({
      setup1: expect.objectContaining({ id: 'setup1', detail: true }),
    });
  });

  it('is loading while the process stream is', () => {
    ctx.value.isLoading = true;
    const { result } = mount('a1');
    expect(result.current.isLoading).toBe(true);
    expect(result.current.isFetching).toBe(true);
  });

  it('stops the attempt, marking the task as stopping meanwhile', async () => {
    let release!: (r: Response) => void;
    fetchMock.mockReturnValue(new Promise<Response>((r) => (release = r)));
    const { result } = mount('a1', 'task-stop-1');

    let done!: Promise<void>;
    act(() => {
      done = result.current.stopExecution();
    });
    expect(result.current.isStopping).toBe(true);
    // A second click while stopping does nothing.
    await act(() => result.current.stopExecution());
    expect(fetchMock).toHaveBeenCalledTimes(1);

    await act(async () => {
      release(ok(null));
      await done;
    });
    expect(fetchMock.mock.calls[0][0]).toBe('/api/task-attempts/a1/stop');
    expect(fetchMock.mock.calls[0][1].method).toBe('POST');
    expect(result.current.isStopping).toBe(false);
  });

  it('rethrows a failed stop and clears the stopping flag', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    fetchMock.mockResolvedValue(
      new Response(JSON.stringify({ success: false, message: 'gone' }), {
        status: 404,
      })
    );
    const { result } = mount('a1', 'task-stop-2');
    await act(async () => {
      await expect(result.current.stopExecution()).rejects.toThrow('gone');
    });
    expect(result.current.isStopping).toBe(false);
  });

  it('does not stop without an attempt', async () => {
    const { result } = mount(undefined, 'task-stop-3');
    await act(() => result.current.stopExecution());
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
