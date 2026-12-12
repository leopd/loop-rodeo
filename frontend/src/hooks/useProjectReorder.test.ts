import { act, renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { Project } from 'shared/types';

const api = vi.hoisted(() => ({ reorder: vi.fn() }));

vi.mock('@/lib/api', () => ({ projectsApi: api }));

import { useProjectReorder } from './useProjectReorder';

function project(id: string, sort_order = 0): Project {
  return {
    id,
    name: id,
    default_agent_working_dir: null,
    agent_prompt: null,
    remote_project_id: null,
    created_at: '2025-01-01T00:00:00Z' as unknown as Date,
    updated_at: '2025-01-01T00:00:00Z' as unknown as Date,
    sort_order,
  };
}

/** Projects as the stream would deliver them: already sorted. */
const stream = (...ids: string[]) => ids.map((id, i) => project(id, i));

/** A promise the test settles by hand, standing in for one save request. */
function deferred() {
  let resolve!: (v: Project[]) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<Project[]>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** Queue up one save per call, returning the handles in call order. */
function queueSaves(n: number) {
  const saves = Array.from({ length: n }, deferred);
  for (const s of saves) api.reorder.mockReturnValueOnce(s.promise);
  return saves;
}

function setup(initial: Project[]) {
  const onError = vi.fn();
  const hook = renderHook(
    ({ projects }) => useProjectReorder(projects, onError),
    { initialProps: { projects: initial } }
  );
  const shown = () => hook.result.current.orderedProjects.map((p) => p.id);
  const move = (activeId: string, overId: string) =>
    act(() => hook.result.current.moveProject(activeId, overId));
  const streamUpdate = (projects: Project[]) => hook.rerender({ projects });
  return { hook, onError, shown, move, streamUpdate };
}

/** Let a settled save's handlers run. */
const flush = () => act(async () => {});

beforeEach(() => {
  api.reorder.mockReset();
});

describe('useProjectReorder', () => {
  it('passes the stream order through when nothing has moved', () => {
    const projects = stream('a', 'b', 'c');
    const { hook } = setup(projects);

    expect(hook.result.current.orderedProjects).toBe(projects);
  });

  it('shows a move immediately and saves the whole new order', () => {
    queueSaves(1);
    const { shown, move } = setup(stream('a', 'b', 'c'));

    move('a', 'c');

    expect(shown()).toEqual(['b', 'c', 'a']);
    expect(api.reorder).toHaveBeenCalledWith(['b', 'c', 'a']);
  });

  it('ignores a drop onto itself or an unknown project', () => {
    const { shown, move } = setup(stream('a', 'b'));

    move('a', 'a');
    move('a', 'gone');

    expect(api.reorder).not.toHaveBeenCalled();
    expect(shown()).toEqual(['a', 'b']);
  });

  it('builds a second move on top of the first, unsaved one', () => {
    queueSaves(2);
    const { shown, move } = setup(stream('a', 'b', 'c'));

    move('a', 'c'); // b c a
    move('c', 'b'); // c b a

    expect(shown()).toEqual(['c', 'b', 'a']);
    expect(api.reorder).toHaveBeenLastCalledWith(['c', 'b', 'a']);
  });
});

describe('useProjectReorder while a save is in flight', () => {
  it('keeps the moved order through unrelated stream updates', () => {
    queueSaves(1);
    const { shown, move, streamUpdate } = setup(stream('a', 'b', 'c'));
    move('a', 'c');

    // e.g. a project was renamed: still the old order on the server.
    streamUpdate(stream('a', 'b', 'c'));

    expect(shown()).toEqual(['b', 'c', 'a']);
  });

  it('puts a project created mid-save at the top', () => {
    queueSaves(1);
    const { shown, move, streamUpdate } = setup(stream('a', 'b'));
    move('a', 'b');

    streamUpdate([project('new', -1), ...stream('a', 'b')]);

    expect(shown()).toEqual(['new', 'b', 'a']);
  });

  it('drops a project deleted mid-save', () => {
    queueSaves(1);
    const { shown, move, streamUpdate } = setup(stream('a', 'b', 'c'));
    move('a', 'c');

    streamUpdate(stream('a', 'c'));

    expect(shown()).toEqual(['c', 'a']);
  });
});

describe('useProjectReorder handing back to the stream', () => {
  it('follows the stream again once it reflects the move', () => {
    const [save] = queueSaves(1);
    const { shown, move, streamUpdate } = setup(stream('a', 'b', 'c'));
    move('a', 'c');

    streamUpdate(stream('b', 'c', 'a'));
    expect(shown()).toEqual(['b', 'c', 'a']);
    save.resolve([]);

    // Proof the local order is gone: a later change elsewhere shows as-is.
    streamUpdate(stream('c', 'b', 'a'));
    expect(shown()).toEqual(['c', 'b', 'a']);
  });

  it('trusts the next stream update after a successful save', async () => {
    const [save] = queueSaves(1);
    const { shown, move, streamUpdate } = setup(stream('a', 'b', 'c'));
    move('a', 'c');

    save.resolve([]);
    await flush();
    // Another tab reordered at the same moment and won.
    streamUpdate(stream('c', 'a', 'b'));

    expect(shown()).toEqual(['c', 'a', 'b']);
  });

  it('keeps the moved order after a successful save until the stream updates', async () => {
    const [save] = queueSaves(1);
    const { shown, move } = setup(stream('a', 'b', 'c'));
    move('a', 'c');

    save.resolve([]);
    await flush();

    expect(shown()).toEqual(['b', 'c', 'a']);
  });
  it('holds a new move made after an earlier save succeeded', async () => {
    const [first] = queueSaves(2);
    const { shown, move } = setup(stream('a', 'b', 'c'));
    move('a', 'c'); // b c a
    first.resolve([]);
    await flush();

    move('b', 'a'); // c a b, before the stream has reported either save

    expect(shown()).toEqual(['c', 'a', 'b']);
  });
});

describe('useProjectReorder failures', () => {
  it('snaps back and reports the error when the save fails', async () => {
    const [save] = queueSaves(1);
    const { shown, move, onError } = setup(stream('a', 'b', 'c'));
    move('a', 'c');

    const error = new Error('nope');
    save.reject(error);
    await flush();

    expect(shown()).toEqual(['a', 'b', 'c']);
    expect(onError).toHaveBeenCalledWith(error);
  });

  it('snaps back to the latest stream order, not the one at drag time', async () => {
    const [save] = queueSaves(1);
    const { shown, move, streamUpdate } = setup(stream('a', 'b'));
    move('a', 'b');
    streamUpdate([project('new', -1), ...stream('a', 'b')]);

    save.reject(new Error('nope'));
    await flush();

    expect(shown()).toEqual(['new', 'a', 'b']);
  });

  it('ignores an earlier save failing after a later move', async () => {
    const [first] = queueSaves(2);
    const { shown, move, onError } = setup(stream('a', 'b', 'c'));
    move('a', 'c'); // b c a
    move('c', 'b'); // c b a

    first.reject(new Error('stale'));
    await flush();

    expect(shown()).toEqual(['c', 'b', 'a']);
    expect(onError).not.toHaveBeenCalled();
  });

  it('snaps back if the latest save fails even though an earlier one worked', async () => {
    const [first, second] = queueSaves(2);
    const { shown, move, onError } = setup(stream('a', 'b', 'c'));
    move('a', 'c');
    move('c', 'b');

    first.resolve([]);
    second.reject(new Error('nope'));
    await flush();

    expect(shown()).toEqual(['a', 'b', 'c']);
    expect(onError).toHaveBeenCalledTimes(1);
  });

  it('an earlier save succeeding does not hand back mid-way through a later one', async () => {
    const [first] = queueSaves(2);
    const { shown, move, streamUpdate } = setup(stream('a', 'b', 'c'));
    move('a', 'c'); // b c a
    move('c', 'b'); // c b a

    first.resolve([]);
    await flush();
    // The stream reports the first save's order; the second is still pending.
    streamUpdate(stream('b', 'c', 'a'));

    expect(shown()).toEqual(['c', 'b', 'a']);
  });
});
