import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import type { Project } from 'shared/types';
import { makeQueryClient } from '@/test/render';
import { makeProject } from '@/test/settingsFixtures';
import { useProjectMutations } from './useProjectMutations';

const fetchMock = vi.fn();
// What the client sees once a fixture has been through JSON (dates become
// strings).
const wire = <T>(value: T): T => JSON.parse(JSON.stringify(value));
const ok = (data: unknown) =>
  new Response(JSON.stringify({ success: true, data }));
const fail = () =>
  new Response(JSON.stringify({ success: false, message: 'bad' }), {
    status: 400,
  });

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

function mount(options?: Parameters<typeof useProjectMutations>[0]) {
  const client = makeQueryClient();
  const invalidate = vi.spyOn(client, 'invalidateQueries');
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
  const hook = renderHook(() => useProjectMutations(options), { wrapper });
  return { ...hook, client, invalidate };
}

describe('useProjectMutations', () => {
  it('creating caches the project and refreshes the list', async () => {
    const project = wire(makeProject({ id: 'p9' }));
    fetchMock.mockResolvedValue(ok(project));
    const onCreateSuccess = vi.fn();
    const { result, client, invalidate } = mount({ onCreateSuccess });
    await act(() =>
      result.current.createProject.mutateAsync({ name: 'x' } as never)
    );
    expect(client.getQueryData(['project', 'p9'])).toEqual(project);
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['projects'] });
    expect(onCreateSuccess).toHaveBeenCalledWith(project);
  });

  it('updating replaces the project in both caches', async () => {
    const before = [
      makeProject({ id: 'p1', name: 'Old' }),
      makeProject({ id: 'p2' }),
    ];
    const updated = wire({ ...before[0], name: 'New' });
    fetchMock.mockResolvedValue(ok(updated));
    const onUpdateSuccess = vi.fn();
    const { result, client } = mount({ onUpdateSuccess });
    client.setQueryData(['projects'], before);

    await act(() =>
      result.current.updateProject.mutateAsync({
        projectId: 'p1',
        data: { name: 'New' } as never,
      })
    );
    expect(fetchMock.mock.calls[0][0]).toBe('/api/projects/p1');
    expect(client.getQueryData(['project', 'p1'])).toEqual(updated);
    expect(
      client.getQueryData<Project[]>(['projects'])!.map((p) => p.name)
    ).toEqual(['New', before[1].name]);
    expect(onUpdateSuccess).toHaveBeenCalledWith(updated);
  });

  it('updating leaves an unloaded list unloaded', async () => {
    fetchMock.mockResolvedValue(ok(makeProject({ id: 'p1' })));
    const { result, client } = mount();
    await act(() =>
      result.current.updateProject.mutateAsync({
        projectId: 'p1',
        data: {} as never,
      })
    );
    expect(client.getQueryData(['projects'])).toBeUndefined();
  });

  it('reports failures', async () => {
    fetchMock.mockImplementation(async () => fail());
    const onCreateError = vi.fn();
    const onUpdateError = vi.fn();
    const { result } = mount({ onCreateError, onUpdateError });
    await act(async () => {
      await result.current.createProject
        .mutateAsync({} as never)
        .catch(() => {});
      await result.current.updateProject
        .mutateAsync({ projectId: 'p1', data: {} as never })
        .catch(() => {});
    });
    expect(onCreateError).toHaveBeenCalledWith(
      expect.objectContaining({ message: 'bad' })
    );
    expect(onUpdateError).toHaveBeenCalled();
  });
});
