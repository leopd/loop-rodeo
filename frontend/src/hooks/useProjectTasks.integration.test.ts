/**
 * The board's task list, end to end: the real `useProjectTasks` on the real
 * `useJsonPatchWsStream`, with only the WebSocket faked. The unit tests stub
 * the stream hook, so nothing else runs the two together, or runs two
 * projects' streams one after the other.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import type { TaskWithAttemptStatus } from 'shared/types';
import { makeTask } from '@/test/fixtures';
import { useProjectTasks } from './useProjectTasks';

class FakeSocket {
  static all: FakeSocket[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  onclose: ((e: { code: number; wasClean: boolean }) => void) | null = null;
  closed = false;

  constructor(public url: string) {
    FakeSocket.all.push(this);
  }

  close() {
    this.closed = true;
  }

  // ---- server side ----
  open() {
    act(() => this.onopen?.());
  }
  send(msg: unknown) {
    act(() => this.onmessage?.({ data: JSON.stringify(msg) }));
  }
  snapshot(tasks: TaskWithAttemptStatus[]) {
    this.send({
      JsonPatch: [
        {
          op: 'replace',
          path: '/tasks',
          value: Object.fromEntries(tasks.map((t) => [t.id, t])),
        },
      ],
    });
    this.send({ Ready: true });
  }
  upsert(task: TaskWithAttemptStatus, op: 'add' | 'replace' = 'replace') {
    this.send({ JsonPatch: [{ op, path: `/tasks/${task.id}`, value: task }] });
  }
  drop() {
    act(() => {
      this.onerror?.();
      this.onclose?.({ code: 1006, wasClean: false });
    });
  }
}

const forProject = (projectId: string) =>
  FakeSocket.all.filter((s) => s.url.includes(`project_id=${projectId}`));
const latest = (projectId: string) => forProject(projectId).at(-1)!;
const ids = (tasks: TaskWithAttemptStatus[]) => tasks.map((t) => t.id).sort();

beforeEach(() => {
  FakeSocket.all = [];
  vi.stubGlobal('WebSocket', FakeSocket);
  vi.useFakeTimers();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function mount(projectId: string) {
  return renderHook(({ id }) => useProjectTasks(id), {
    initialProps: { id: projectId },
  });
}

describe('the board’s task stream', () => {
  it('loads the snapshot, then follows live changes', () => {
    const { result } = mount('pA');
    expect(result.current.isLoading).toBe(true);

    const ws = latest('pA');
    ws.open();
    ws.snapshot([makeTask({ id: 'a1', project_id: 'pA' })]);
    expect(result.current.isLoading).toBe(false);
    expect(ids(result.current.tasks)).toEqual(['a1']);

    ws.upsert(makeTask({ id: 'a2', project_id: 'pA' }), 'add');
    ws.upsert(
      makeTask({ id: 'a1', project_id: 'pA', status: 'inreview' }),
      'replace'
    );
    expect(ids(result.current.tasks)).toEqual(['a1', 'a2']);
    expect(result.current.tasksById.a1.status).toBe('inreview');
    expect(result.current.tasksByStatus.inreview.map((t) => t.id)).toEqual([
      'a1',
    ]);

    ws.send({ JsonPatch: [{ op: 'remove', path: '/tasks/a2' }] });
    expect(ids(result.current.tasks)).toEqual(['a1']);
  });

  it('treats an update for a task it has not seen yet as an add', () => {
    // The server's change events can overtake each other: an update for a new
    // task may arrive before the insert.
    const { result } = mount('pA');
    const ws = latest('pA');
    ws.open();
    ws.snapshot([]);
    ws.upsert(makeTask({ id: 'a9', project_id: 'pA' }), 'replace');
    expect(ids(result.current.tasks)).toEqual(['a9']);
  });

  it('switching projects shows only the new project’s tasks', () => {
    const { result, rerender } = mount('pA');
    const a = latest('pA');
    a.open();
    a.snapshot([makeTask({ id: 'a1', project_id: 'pA' })]);

    rerender({ id: 'pB' });
    expect(a.closed).toBe(true);
    // Nothing of A's while B loads.
    expect(result.current.tasks).toEqual([]);
    expect(result.current.isLoading).toBe(true);

    const b = latest('pB');
    b.open();
    b.snapshot([makeTask({ id: 'b1', project_id: 'pB' })]);
    expect(ids(result.current.tasks)).toEqual(['b1']);
  });

  it('ignores whatever the old project’s socket still delivers', () => {
    const { result, rerender } = mount('pA');
    const a = latest('pA');
    a.open();
    a.snapshot([makeTask({ id: 'a1', project_id: 'pA' })]);

    rerender({ id: 'pB' });
    const b = latest('pB');
    b.open();
    b.snapshot([makeTask({ id: 'b1', project_id: 'pB' })]);

    // A's socket was closed, but messages already in flight can still land.
    a.upsert(makeTask({ id: 'a2', project_id: 'pA' }), 'add');
    a.drop();
    vi.advanceTimersByTime(10_000);

    expect(ids(result.current.tasks)).toEqual(['b1']);
    expect(forProject('pA')).toHaveLength(1); // A was not reconnected
  });

  it('going back to a project starts again from a fresh snapshot', () => {
    const { result, rerender } = mount('pA');
    latest('pA').open();
    latest('pA').snapshot([makeTask({ id: 'a1', project_id: 'pA' })]);
    rerender({ id: 'pB' });
    latest('pB').open();
    latest('pB').snapshot([makeTask({ id: 'b1', project_id: 'pB' })]);

    rerender({ id: 'pA' });
    expect(forProject('pA')).toHaveLength(2);
    const again = latest('pA');
    again.open();
    // a1 was deleted while we were away.
    again.snapshot([makeTask({ id: 'a3', project_id: 'pA' })]);
    expect(ids(result.current.tasks)).toEqual(['a3']);
  });

  it('reconnects with backoff after the connection drops and reloads the snapshot', () => {
    const { result } = mount('pA');
    const first = latest('pA');
    first.open();
    first.snapshot([makeTask({ id: 'a1', project_id: 'pA' })]);

    first.drop();
    expect(result.current.error).toBe('Connection failed');
    expect(result.current.isConnected).toBe(false);
    expect(forProject('pA')).toHaveLength(1);

    act(() => vi.advanceTimersByTime(2000));
    expect(forProject('pA')).toHaveLength(2);
    const second = latest('pA');
    second.open();
    expect(result.current.error).toBeNull();
    second.snapshot([
      makeTask({ id: 'a1', project_id: 'pA' }),
      makeTask({ id: 'a2', project_id: 'pA' }),
    ]);
    expect(ids(result.current.tasks)).toEqual(['a1', 'a2']);
  });

  // The code comment in useJsonPatchWsStream says 1s, 2s, 4s, 8s, but the
  // attempt counter is bumped before the delay is computed, so the first
  // retry already waits 2s.
  it('backs off 2s, 4s, 8s, then stays at 8s while the server is down', () => {
    mount('pA');
    latest('pA').drop();
    const gaps: number[] = [];
    for (let i = 0; i < 5; i++) {
      const before = forProject('pA').length;
      let waited = 0;
      while (forProject('pA').length === before) {
        act(() => vi.advanceTimersByTime(250));
        waited += 250;
        if (waited > 20_000) throw new Error('never reconnected');
      }
      gaps.push(waited);
      latest('pA').drop();
    }
    expect(gaps).toEqual([2000, 4000, 8000, 8000, 8000]);
  });

  it('stops reconnecting once unmounted', () => {
    const { unmount } = mount('pA');
    latest('pA').drop();
    unmount();
    act(() => vi.advanceTimersByTime(60_000));
    expect(forProject('pA')).toHaveLength(1);
  });

  // Known gap, not yet decided: on every reconnect attempt the stream hook
  // throws away what it had (its effect cleanup clears `data`), so while the
  // server is unreachable the board has no tasks and shows its "no tasks yet,
  // create your first" state under the reconnecting banner. Upstream tried to
  // keep the tasks ("don't hide tasks if streams fail", b56662ea) and reverted
  // it (527993b6). Unskip if that is fixed.
  it.skip('keeps showing the last known tasks while it reconnects', () => {
    const { result } = mount('pA');
    latest('pA').open();
    latest('pA').snapshot([makeTask({ id: 'a1', project_id: 'pA' })]);
    latest('pA').drop();
    act(() => vi.advanceTimersByTime(2000)); // first retry starts
    expect(forProject('pA')).toHaveLength(2);
    expect(ids(result.current.tasks)).toEqual(['a1']);
  });
});
