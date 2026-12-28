/**
 * `useDevServer` on the real `useAttemptExecution`, with the process list
 * context and `fetch` faked.
 */
import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import type { ExecutionProcess } from 'shared/types';
import { makeQueryClient } from '@/test/render';
import { useDevServer } from './useDevServer';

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
const ok = (data: unknown = null) =>
  new Response(JSON.stringify({ success: true, data }));

const devServer = (
  id: string,
  status: string,
  workingDir: string,
  startedAt: string
) =>
  ({
    id,
    run_reason: 'devserver',
    status,
    started_at: startedAt,
    executor_action: {
      typ: { type: 'ScriptRequest', working_dir: workingDir },
    },
  }) as unknown as ExecutionProcess;

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
  fetchMock.mockImplementation(async () => ok());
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

function mount(options?: Parameters<typeof useDevServer>[1]) {
  const client = makeQueryClient();
  const invalidate = vi.spyOn(client, 'invalidateQueries');
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
  const hook = renderHook(() => useDevServer('a1', options), { wrapper });
  const keys = () => invalidate.mock.calls.map(([f]) => f?.queryKey);
  return { ...hook, keys };
}

describe('useDevServer', () => {
  it('lists running dev servers, and the latest per working dir', () => {
    ctx.value.executionProcessesVisible = [
      devServer('old', 'completed', 'web', '2026-01-01T00:00:00Z'),
      devServer('new', 'running', 'web', '2026-01-01T01:00:00Z'),
      devServer('api', 'killed', 'api', '2026-01-01T00:30:00Z'),
      { id: 'agent', run_reason: 'codingagent', status: 'running' },
    ];
    const { result } = mount();
    expect(result.current.runningDevServers.map((p) => p.id)).toEqual(['new']);
    expect(result.current.devServerProcesses.map((p) => p.id)).toEqual([
      'new',
      'api',
    ]);
  });

  it('stays "starting" after the request until the process shows up', async () => {
    const onStartSuccess = vi.fn();
    const { result, rerender, keys } = mount({ onStartSuccess });
    act(() => result.current.start());
    expect(result.current.isStarting).toBe(true);
    await waitFor(() => expect(onStartSuccess).toHaveBeenCalled());

    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/task-attempts/a1/start-dev-server'
    );
    expect(keys()).toEqual(
      expect.arrayContaining([
        ['executionProcesses', 'a1'],
        ['workspace-summaries'],
      ])
    );
    // The request is done, but no server is running yet.
    expect(result.current.isStarting).toBe(true);

    ctx.value = {
      ...ctx.value,
      executionProcessesVisible: [
        devServer('ds', 'running', 'web', '2026-01-01T00:00:00Z'),
      ],
    };
    rerender();
    await waitFor(() => expect(result.current.isStarting).toBe(false));
  });

  it('reports a failed start and stops showing "starting"', async () => {
    fetchMock.mockImplementation(
      async () =>
        new Response(JSON.stringify({ success: false, message: 'no script' }), {
          status: 400,
        })
    );
    const onStartError = vi.fn();
    const { result } = mount({ onStartError });
    act(() => result.current.start());
    await waitFor(() => expect(onStartError).toHaveBeenCalled());
    expect(onStartError.mock.calls[0][0].message).toBe('no script');
    await waitFor(() => expect(result.current.isStarting).toBe(false));
  });

  it('stops every running dev server and refreshes their details', async () => {
    ctx.value.executionProcessesVisible = [
      devServer('ds1', 'running', 'web', '2026-01-01T00:00:00Z'),
      devServer('ds2', 'running', 'api', '2026-01-01T00:00:00Z'),
    ];
    const onStopSuccess = vi.fn();
    const { result, keys } = mount({ onStopSuccess });
    act(() => result.current.stop());
    await waitFor(() => expect(onStopSuccess).toHaveBeenCalled());

    expect(fetchMock.mock.calls.map(([u]) => u).sort()).toEqual([
      '/api/execution-processes/ds1/stop',
      '/api/execution-processes/ds2/stop',
    ]);
    expect(keys()).toEqual(
      expect.arrayContaining([
        ['processDetails', 'ds1'],
        ['processDetails', 'ds2'],
      ])
    );
  });

  it('stopping with nothing running sends nothing', async () => {
    const onStopSuccess = vi.fn();
    const { result } = mount({ onStopSuccess });
    act(() => result.current.stop());
    await waitFor(() => expect(onStopSuccess).toHaveBeenCalled());
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it('reports a failed stop', async () => {
    ctx.value.executionProcessesVisible = [
      devServer('ds1', 'running', 'web', '2026-01-01T00:00:00Z'),
    ];
    fetchMock.mockImplementation(
      async () => new Response('{}', { status: 500 })
    );
    const onStopError = vi.fn();
    const { result } = mount({ onStopError });
    act(() => result.current.stop());
    await waitFor(() => expect(onStopError).toHaveBeenCalled());
  });
});
