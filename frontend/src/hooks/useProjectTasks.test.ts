import { renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { makeTask } from '@/test/fixtures';
import type { TaskWithAttemptStatus } from 'shared/types';

const stream = vi.hoisted(() => ({
  endpoint: '',
  enabled: false,
  value: {
    data: undefined as
      | { tasks: Record<string, TaskWithAttemptStatus> }
      | undefined,
    isConnected: true,
    isInitialized: true,
    error: null as string | null,
  },
}));

vi.mock('./useJsonPatchWsStream', () => ({
  useJsonPatchWsStream: (endpoint: string, enabled: boolean) => {
    stream.endpoint = endpoint;
    stream.enabled = enabled;
    return stream.value;
  },
}));

import { useProjectTasks } from './useProjectTasks';

const streamTasks = (...tasks: TaskWithAttemptStatus[]) => {
  stream.value.data = {
    tasks: Object.fromEntries(tasks.map((t) => [t.id, t])),
  };
};

const ids = (tasks: TaskWithAttemptStatus[]) => tasks.map((t) => t.id);

beforeEach(() => {
  stream.value = {
    data: undefined,
    isConnected: true,
    isInitialized: true,
    error: null,
  };
});

describe('useProjectTasks', () => {
  it('subscribes to the task stream for the project', () => {
    renderHook(() => useProjectTasks('p 1'));

    expect(stream.endpoint).toBe('/api/tasks/stream/ws?project_id=p%201');
    expect(stream.enabled).toBe(true);
  });

  it('does not subscribe without a project', () => {
    renderHook(() => useProjectTasks(''));

    expect(stream.enabled).toBe(false);
  });

  it('is empty before the first snapshot', () => {
    stream.value.isInitialized = false;
    const { result } = renderHook(() => useProjectTasks('p1'));

    expect(result.current.tasks).toEqual([]);
    expect(result.current.isLoading).toBe(true);
  });

  it('stops loading once the snapshot arrives', () => {
    streamTasks();
    const { result } = renderHook(() => useProjectTasks('p1'));

    expect(result.current.isLoading).toBe(false);
  });

  it('stops loading on error even without a snapshot', () => {
    stream.value.isInitialized = false;
    stream.value.error = 'boom';
    const { result } = renderHook(() => useProjectTasks('p1'));

    expect(result.current.isLoading).toBe(false);
    expect(result.current.error).toBe('boom');
  });

  it('indexes tasks by id', () => {
    const a = makeTask({ id: 'a' });
    streamTasks(a);
    const { result } = renderHook(() => useProjectTasks('p1'));

    expect(result.current.tasksById).toEqual({ a });
  });

  it('groups tasks by status, with an entry for every status', () => {
    streamTasks(
      makeTask({ id: 'a', status: 'todo' }),
      makeTask({ id: 'b', status: 'done' }),
      makeTask({ id: 'c', status: 'todo' })
    );
    const { result } = renderHook(() => useProjectTasks('p1'));
    const byStatus = result.current.tasksByStatus;

    expect(Object.keys(byStatus).sort()).toEqual(
      ['cancelled', 'done', 'inprogress', 'inreview', 'todo'].sort()
    );
    expect(ids(byStatus.todo).sort()).toEqual(['a', 'c']);
    expect(ids(byStatus.done)).toEqual(['b']);
    expect(byStatus.inprogress).toEqual([]);
  });

  it('lists every task newest first', () => {
    streamTasks(
      makeTask({ id: 'old', created_at: '2026-01-01T00:00:00Z' }),
      makeTask({ id: 'new', created_at: '2026-03-01T00:00:00Z' }),
      makeTask({
        id: 'mid',
        status: 'done',
        created_at: '2026-02-01T00:00:00Z',
      })
    );
    const { result } = renderHook(() => useProjectTasks('p1'));

    expect(ids(result.current.tasks)).toEqual(['new', 'mid', 'old']);
  });

  it('orders each column as the board shows it', () => {
    streamTasks(
      makeTask({ id: 'bottom', position: 5 }),
      makeTask({ id: 'top', position: -1 }),
      makeTask({ id: 'mid', position: 2 })
    );
    const { result } = renderHook(() => useProjectTasks('p1'));

    expect(ids(result.current.tasksByStatus.todo)).toEqual([
      'top',
      'mid',
      'bottom',
    ]);
  });
});
