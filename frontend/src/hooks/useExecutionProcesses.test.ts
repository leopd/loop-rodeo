/**
 * The real `useExecutionProcesses` on the real `useJsonPatchWsStream`, with
 * only the WebSocket faked.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook } from '@testing-library/react';
import { ExecutionProcessStatus, type ExecutionProcess } from 'shared/types';
import { FakeWebSocket } from '@/test/fakeWebSocket';
import { useExecutionProcesses } from './useExecutionProcesses';

const proc = (
  id: string,
  overrides: Partial<ExecutionProcess> = {}
): ExecutionProcess =>
  ({
    id,
    session_id: 's1',
    run_reason: 'codingagent',
    status: ExecutionProcessStatus.completed,
    created_at: '2026-01-01T00:00:00Z',
    ...overrides,
  }) as ExecutionProcess;

function snapshot(ws: FakeWebSocket, procs: ExecutionProcess[]) {
  ws.send({
    JsonPatch: [
      {
        op: 'replace',
        path: '/execution_processes',
        value: Object.fromEntries(procs.map((p) => [p.id, p])),
      },
    ],
  });
  ws.send({ Ready: true });
}

beforeEach(() => {
  FakeWebSocket.all = [];
  vi.stubGlobal('WebSocket', FakeWebSocket);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('useExecutionProcesses', () => {
  it('does nothing without a session', () => {
    const { result } = renderHook(() => useExecutionProcesses(undefined));
    expect(FakeWebSocket.all).toHaveLength(0);
    expect(result.current.isLoading).toBe(false);
    expect(result.current.executionProcesses).toEqual([]);
  });

  it('builds the stream URL, with show_soft_deleted only when given', () => {
    renderHook(() => useExecutionProcesses('s1'));
    expect(FakeWebSocket.latest().url).toBe(
      '/api/execution-processes/stream/session/ws?session_id=s1'
    );
    renderHook(() => useExecutionProcesses('s2', { showSoftDeleted: true }));
    expect(FakeWebSocket.latest().url).toBe(
      '/api/execution-processes/stream/session/ws?session_id=s2&show_soft_deleted=true'
    );
  });

  it('loads until the snapshot, then lists processes oldest first', () => {
    const { result } = renderHook(() => useExecutionProcesses('s1'));
    expect(result.current.isLoading).toBe(true);
    const ws = FakeWebSocket.latest();
    ws.open();
    snapshot(ws, [
      proc('late', { created_at: '2026-01-01T00:00:09Z' as never }),
      proc('early', { created_at: '2026-01-01T00:00:01Z' as never }),
    ]);

    expect(result.current.isLoading).toBe(false);
    expect(result.current.isConnected).toBe(true);
    expect(result.current.executionProcesses.map((p) => p.id)).toEqual([
      'early',
      'late',
    ]);
    expect(Object.keys(result.current.executionProcessesById).sort()).toEqual([
      'early',
      'late',
    ]);
  });

  it.each([
    ['codingagent', ExecutionProcessStatus.running, true],
    ['setupscript', ExecutionProcessStatus.running, true],
    ['cleanupscript', ExecutionProcessStatus.running, true],
    ['archivescript', ExecutionProcessStatus.running, true],
    ['devserver', ExecutionProcessStatus.running, false],
    ['codingagent', ExecutionProcessStatus.completed, false],
  ] as const)(
    'a %s process that is %s makes the attempt running: %s',
    (run_reason, status, running) => {
      const { result } = renderHook(() => useExecutionProcesses('s1'));
      const ws = FakeWebSocket.latest();
      ws.open();
      snapshot(ws, [proc('p', { run_reason, status })]);
      expect(result.current.isAttemptRunning).toBe(running);
    }
  );

  it('follows live status changes', () => {
    const { result } = renderHook(() => useExecutionProcesses('s1'));
    const ws = FakeWebSocket.latest();
    ws.open();
    snapshot(ws, [proc('p', { status: ExecutionProcessStatus.running })]);
    expect(result.current.isAttemptRunning).toBe(true);

    ws.send({
      JsonPatch: [
        {
          op: 'replace',
          path: '/execution_processes/p',
          value: proc('p', { status: ExecutionProcessStatus.completed }),
        },
      ],
    });
    expect(result.current.isAttemptRunning).toBe(false);
  });

  it('stops loading when the stream fails', () => {
    const { result } = renderHook(() => useExecutionProcesses('s1'));
    FakeWebSocket.latest().drop();
    expect(result.current.error).toBe('Connection failed');
    expect(result.current.isLoading).toBe(false);
  });
});
