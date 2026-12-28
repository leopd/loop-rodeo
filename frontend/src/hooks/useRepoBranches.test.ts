import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { makeQueryClient } from '@/test/render';
import { useMultiRepoBranches, useRepoBranches } from './useRepoBranches';

const fetchMock = vi.fn();

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
  fetchMock.mockImplementation(async (url: string) => {
    const id = url.split('/')[3];
    if (id === 'bad') {
      return new Response(JSON.stringify({ success: false }), { status: 500 });
    }
    return new Response(
      JSON.stringify({ success: true, data: [{ name: `${id}-main` }] })
    );
  });
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

const wrapper = ({ children }: { children: ReactNode }) =>
  createElement(QueryClientProvider, { client: makeQueryClient() }, children);

describe('useRepoBranches', () => {
  it('fetches the branches of one repo', async () => {
    const { result } = renderHook(() => useRepoBranches('r1'), { wrapper });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual([{ name: 'r1-main' }]);
    expect(fetchMock.mock.calls[0][0]).toBe('/api/repos/r1/branches');
  });

  it('fetches nothing without a repo or when disabled', () => {
    renderHook(() => useRepoBranches(null), { wrapper });
    renderHook(() => useRepoBranches('r1', { enabled: false }), { wrapper });
    expect(fetchMock).not.toHaveBeenCalled();
  });
});

describe('useMultiRepoBranches', () => {
  it('maps each repo to its branches', async () => {
    const { result } = renderHook(() => useMultiRepoBranches(['r1', 'r2']), {
      wrapper,
    });
    expect(result.current.isLoading).toBe(true);
    await waitFor(() => expect(result.current.isLoading).toBe(false));
    expect(result.current.branchesByRepo).toEqual({
      r1: [{ name: 'r1-main' }],
      r2: [{ name: 'r2-main' }],
    });
    expect(result.current.isError).toBe(false);
  });

  it('reports an error and leaves the failed repo out', async () => {
    const { result } = renderHook(() => useMultiRepoBranches(['r1', 'bad']), {
      wrapper,
    });
    await waitFor(() => expect(result.current.isError).toBe(true));
    await waitFor(() => expect(result.current.isLoading).toBe(false));
    expect(Object.keys(result.current.branchesByRepo)).toEqual(['r1']);
  });
});
