import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { makeQueryClient } from '@/test/render';
import { useImageMetadata } from './useImageMetadata';

const fetchMock = vi.fn();
const meta = { exists: true, file_name: 'a.png', path: '.vibe-images/a.png' };

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  fetchMock.mockImplementation(
    async () => new Response(JSON.stringify({ success: true, data: meta }))
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

const wrapper = ({ children }: { children: ReactNode }) =>
  createElement(QueryClientProvider, { client: makeQueryClient() }, children);

describe('useImageMetadata', () => {
  it('asks the attempt for a .vibe-images file', async () => {
    const { result } = renderHook(
      () => useImageMetadata('a1', '.vibe-images/a b.png', 't1'),
      { wrapper }
    );
    await waitFor(() => expect(result.current.data).toEqual(meta));
    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/task-attempts/a1/images/metadata?path=.vibe-images%2Fa%20b.png'
    );
  });

  it('asks the task when there is no attempt yet', async () => {
    const { result } = renderHook(
      () => useImageMetadata(undefined, '.vibe-images/a.png', 't1'),
      { wrapper }
    );
    await waitFor(() => expect(result.current.isLoading).toBe(false));
    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/images/task/t1/metadata?path=.vibe-images%2Fa.png'
    );
  });

  it('uses a local (not yet uploaded) image without asking', () => {
    const local = {
      path: '.vibe-images/a.png',
      file_name: 'a.png',
      size_bytes: 1234,
      format: 'png',
      proxy_url: 'blob:x',
    };
    const { result } = renderHook(
      () => useImageMetadata('a1', '.vibe-images/a.png', undefined, [local]),
      { wrapper }
    );
    expect(result.current).toEqual({
      data: {
        exists: true,
        file_name: 'a.png',
        path: '.vibe-images/a.png',
        size_bytes: 1234n,
        format: 'png',
        proxy_url: 'blob:x',
      },
      isLoading: false,
    });
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it('asks nothing for other images, or with no attempt or task', () => {
    renderHook(() => useImageMetadata('a1', 'https://x/y.png'), { wrapper });
    renderHook(() => useImageMetadata(undefined, '.vibe-images/a.png'), {
      wrapper,
    });
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
