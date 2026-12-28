import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { makeQueryClient } from '@/test/render';
import { useProfiles } from './useProfiles';

const fetchMock = vi.fn();
const ok = (data: unknown) =>
  new Response(JSON.stringify({ success: true, data }));

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

function mount() {
  const client = makeQueryClient();
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
  return renderHook(() => useProfiles(), { wrapper });
}

describe('useProfiles', () => {
  it('loads the profiles file and parses it', async () => {
    fetchMock.mockImplementation(async () =>
      ok({ content: '{"executors":{}}', path: '/cfg/profiles.json' })
    );
    const { result } = mount();
    expect(result.current.isLoading).toBe(true);
    expect(result.current.profilesContent).toBe('');
    await waitFor(() => expect(result.current.isLoading).toBe(false));
    expect(result.current.profilesContent).toBe('{"executors":{}}');
    expect(result.current.parsedProfiles).toEqual({ executors: {} });
    expect(result.current.profilesPath).toBe('/cfg/profiles.json');
  });

  it('parses to null when the file is not valid JSON', async () => {
    fetchMock.mockImplementation(async () => ok({ content: '{', path: 'p' }));
    const { result } = mount();
    await waitFor(() => expect(result.current.profilesContent).toBe('{'));
    expect(result.current.parsedProfiles).toBeNull();
  });

  it('saves, and shows the saved content without reloading', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) =>
      init?.method === 'PUT' ? ok('ok') : ok({ content: '{}', path: 'p' })
    );
    const { result } = mount();
    await waitFor(() => expect(result.current.isLoading).toBe(false));

    await act(() => result.current.saveParsed({ a: 1 }));
    const put = fetchMock.mock.calls.find(([, i]) => i?.method === 'PUT')!;
    expect(put[0]).toBe('/api/profiles');
    expect(put[1].body).toBe('{\n  "a": 1\n}');
    await waitFor(() =>
      expect(result.current.parsedProfiles).toEqual({ a: 1 })
    );
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it('rejects a failed save', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) =>
      init?.method === 'PUT'
        ? new Response(
            JSON.stringify({ success: false, message: 'invalid profile' }),
            { status: 400 }
          )
        : ok({ content: '{}', path: 'p' })
    );
    const { result } = mount();
    await waitFor(() => expect(result.current.isLoading).toBe(false));
    await act(async () => {
      await expect(result.current.save('{"x":1}')).rejects.toThrow(
        'invalid profile'
      );
    });
    expect(result.current.profilesContent).toBe('{}');
  });
});
