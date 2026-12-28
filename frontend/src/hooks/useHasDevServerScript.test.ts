import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { makeQueryClient } from '@/test/render';
import { useHasDevServerScript } from './useHasDevServerScript';

const fetchMock = vi.fn();

beforeEach(() => vi.stubGlobal('fetch', fetchMock));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

const wrapper = ({ children }: { children: ReactNode }) =>
  createElement(QueryClientProvider, { client: makeQueryClient() }, children);

const withRepos = (scripts: (string | null)[]) =>
  fetchMock.mockResolvedValue(
    new Response(
      JSON.stringify({
        success: true,
        data: scripts.map((dev_server_script, i) => ({
          id: `r${i}`,
          dev_server_script,
        })),
      })
    )
  );

describe('useHasDevServerScript', () => {
  it('is true when any repo has a dev script', async () => {
    withRepos([null, '  ', 'npm run dev']);
    const { result } = renderHook(() => useHasDevServerScript('p1'), {
      wrapper,
    });
    await waitFor(() => expect(result.current.data).toBe(true));
    expect(fetchMock.mock.calls[0][0]).toBe('/api/projects/p1/repositories');
  });

  it('ignores blank scripts', async () => {
    withRepos([null, '  \n ']);
    const { result } = renderHook(() => useHasDevServerScript('p1'), {
      wrapper,
    });
    await waitFor(() => expect(result.current.data).toBe(false));
  });

  it('asks nothing without a project', () => {
    renderHook(() => useHasDevServerScript(undefined), { wrapper });
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
