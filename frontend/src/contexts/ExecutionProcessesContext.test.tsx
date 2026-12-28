import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import {
  ExecutionProcessStatus as Status,
  type ExecutionProcess,
} from 'shared/types';
import {
  ExecutionProcessesProvider,
  useExecutionProcessesContext,
} from './ExecutionProcessesContext';

const stream = vi.hoisted(() => ({
  processes: [] as ExecutionProcess[],
  isAttemptRunning: false,
  calls: [] as unknown[][],
}));
vi.mock('@/hooks/useExecutionProcesses', () => ({
  useExecutionProcesses: (...args: unknown[]) => {
    stream.calls.push(args);
    return {
      executionProcesses: stream.processes,
      executionProcessesById: Object.fromEntries(
        stream.processes.map((p) => [p.id, p])
      ),
      isAttemptRunning: stream.isAttemptRunning,
      isLoading: false,
      isConnected: true,
      error: null,
    };
  },
}));

afterEach(cleanup);

const proc = (
  id: string,
  run_reason: ExecutionProcess['run_reason'],
  status: ExecutionProcess['status'],
  dropped = false
) => ({ id, run_reason, status, dropped }) as ExecutionProcess;

function setup() {
  stream.calls = [];
  return renderHook(() => useExecutionProcessesContext(), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <ExecutionProcessesProvider attemptId="a1" sessionId="s1">
        {children}
      </ExecutionProcessesProvider>
    ),
  }).result;
}

describe('ExecutionProcessesProvider', () => {
  it('streams the session including soft-deleted processes', () => {
    stream.processes = [];
    setup();
    expect(stream.calls[0]).toEqual(['s1', { showSoftDeleted: true }]);
  });

  it('hides dropped processes from the visible lists only', () => {
    stream.processes = [
      proc('p1', 'codingagent', Status.completed),
      proc('p2', 'codingagent', Status.completed, true),
    ];
    stream.isAttemptRunning = true;
    const r = setup();

    expect(r.current.executionProcessesAll.map((p) => p.id)).toEqual([
      'p1',
      'p2',
    ]);
    expect(Object.keys(r.current.executionProcessesByIdAll)).toEqual([
      'p1',
      'p2',
    ]);
    expect(r.current.isAttemptRunningAll).toBe(true);
    expect(r.current.executionProcessesVisible.map((p) => p.id)).toEqual([
      'p1',
    ]);
    expect(Object.keys(r.current.executionProcessesByIdVisible)).toEqual([
      'p1',
    ]);
    expect(r.current.isConnected).toBe(true);
  });

  it.each([
    ['codingagent', Status.running, false, true],
    ['setupscript', Status.running, false, true],
    ['cleanupscript', Status.running, false, true],
    ['archivescript', Status.running, false, true],
    // A dev server doesn't make the attempt "running".
    ['devserver', Status.running, false, false],
    ['codingagent', Status.completed, false, false],
    // Nor does a dropped one.
    ['codingagent', Status.running, true, false],
  ] as const)(
    '%s %s (dropped: %s) → running: %s',
    (reason, status, dropped, running) => {
      stream.processes = [proc('p', reason, status, dropped)];
      expect(setup().current.isAttemptRunningVisible).toBe(running);
    }
  );

  it('throws outside the provider', () => {
    expect(() => renderHook(() => useExecutionProcessesContext())).toThrow(
      /within ExecutionProcessesProvider/
    );
  });
});
