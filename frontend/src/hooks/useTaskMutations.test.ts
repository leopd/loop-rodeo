import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter, useLocation } from 'react-router-dom';
import { makeQueryClient } from '@/test/render';
import { makeTask } from '@/test/fixtures';
import { useTaskMutations } from './useTaskMutations';

const fetchMock = vi.fn();
const ok = (data: unknown) =>
  new Response(JSON.stringify({ success: true, data }));

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

function mount(projectId?: string) {
  const client = makeQueryClient();
  const invalidate = vi.spyOn(client, 'invalidateQueries');
  const remove = vi.spyOn(client, 'removeQueries');
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(
      QueryClientProvider,
      { client },
      createElement(
        MemoryRouter,
        { initialEntries: ['/local-projects/p1/tasks?view=diffs'] },
        children
      )
    );
  const hook = renderHook(
    () => ({ m: useTaskMutations(projectId), location: useLocation() }),
    { wrapper }
  );
  const keys = () => invalidate.mock.calls.map(([f]) => f?.queryKey);
  return { ...hook, keys, remove };
}

describe('useTaskMutations', () => {
  it('creating a task refreshes lists and opens its latest attempt', async () => {
    const task = makeTask({ id: 't9', project_id: 'p1' });
    fetchMock.mockResolvedValue(ok(task));
    const { result, keys } = mount('p1');

    await act(() =>
      result.current.m.createTask.mutateAsync({ title: 'T' } as never)
    );

    expect(fetchMock.mock.calls[0][0]).toBe('/api/tasks');
    expect(keys()).toContainEqual(['tasks']);
    const { pathname, search } = result.current.location;
    expect(pathname).toBe('/local-projects/p1/tasks/t9/attempts/latest');
    // The view the user was in is kept.
    expect(search).toBe('?view=diffs');
  });

  it('creating a subtask also refreshes its parent’s relationships', async () => {
    fetchMock.mockResolvedValue(
      ok(makeTask({ id: 't9', parent_workspace_id: 'w1' }))
    );
    const { result, keys } = mount();
    await act(() =>
      result.current.m.createAndStart.mutateAsync({ task: {} } as never)
    );
    expect(fetchMock.mock.calls[0][0]).toBe('/api/tasks/create-and-start');
    expect(keys()).toContainEqual(['taskRelationships', 'w1']);
    // No project: stays put.
    expect(result.current.location.pathname).toBe('/local-projects/p1/tasks');
  });

  it('create-and-start navigates like create', async () => {
    fetchMock.mockResolvedValue(ok(makeTask({ id: 't3' })));
    const { result } = mount('p1');
    await act(() =>
      result.current.m.createAndStart.mutateAsync({ task: {} } as never)
    );
    expect(result.current.location.pathname).toBe(
      '/local-projects/p1/tasks/t3/attempts/latest'
    );
  });

  it('updating refreshes the list and that task', async () => {
    fetchMock.mockResolvedValue(ok(makeTask({ id: 't1' })));
    const { result, keys } = mount('p1');
    await act(() =>
      result.current.m.updateTask.mutateAsync({
        taskId: 't1',
        data: { title: 'x' } as never,
      })
    );
    expect(fetchMock.mock.calls[0][0]).toBe('/api/tasks/t1');
    expect(fetchMock.mock.calls[0][1].method).toBe('PUT');
    expect(keys()).toEqual(
      expect.arrayContaining([['tasks'], ['tasks', 't1']])
    );
  });

  it('deleting drops the cached task and refreshes related lists', async () => {
    fetchMock.mockResolvedValue(ok(null));
    const { result, keys, remove } = mount('p1');
    await act(() => result.current.m.deleteTask.mutateAsync('t1'));
    expect(fetchMock.mock.calls[0][1].method).toBe('DELETE');
    expect(remove).toHaveBeenCalledWith({
      queryKey: ['task', 't1'],
      exact: true,
    });
    expect(keys()).toEqual(
      expect.arrayContaining([
        ['tasks'],
        ['tasks', 't1'],
        ['taskRelationships'],
        ['workspace-summaries'],
      ])
    );
  });

  it('a failure navigates nowhere and invalidates nothing', async () => {
    const { result, keys } = mount('p1');
    for (const run of [
      () => result.current.m.createTask.mutateAsync({} as never),
      () => result.current.m.createAndStart.mutateAsync({} as never),
      () =>
        result.current.m.updateTask.mutateAsync({
          taskId: 't',
          data: {} as never,
        }),
      () => result.current.m.deleteTask.mutateAsync('t'),
    ]) {
      fetchMock.mockResolvedValueOnce(
        new Response(JSON.stringify({ success: false, message: 'bad' }), {
          status: 400,
        })
      );
      await act(async () => {
        await expect(run()).rejects.toThrow('bad');
      });
    }
    expect(keys()).toEqual([]);
    expect(result.current.location.pathname).toBe('/local-projects/p1/tasks');
  });
});
