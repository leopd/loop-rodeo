/**
 * The real `useScratch` on the real `useJsonPatchWsStream`, with only the
 * WebSocket and `fetch` faked.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook } from '@testing-library/react';
import { ScratchType } from 'shared/types';
import { FakeWebSocket } from '@/test/fakeWebSocket';
import { useScratch } from './useScratch';

const fetchMock = vi.fn();

beforeEach(() => {
  FakeWebSocket.all = [];
  vi.stubGlobal('WebSocket', FakeWebSocket);
  vi.stubGlobal('fetch', fetchMock);
  fetchMock.mockImplementation(
    async () => new Response(JSON.stringify({ success: true, data: null }))
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

const scratch = (extra: object = {}) => ({
  id: 't1',
  payload: { type: 'DRAFT_TASK', data: 'hello' },
  created_at: 'x',
  updated_at: 'x',
  ...extra,
});

describe('useScratch', () => {
  it('opens nothing for an empty id or when disabled', () => {
    renderHook(() => useScratch(ScratchType.DRAFT_TASK, ''));
    renderHook(() =>
      useScratch(ScratchType.DRAFT_TASK, 't1', { enabled: false })
    );
    expect(FakeWebSocket.all).toHaveLength(0);
  });

  it('streams the scratch, and treats a deleted one as absent', () => {
    const { result } = renderHook(() =>
      useScratch(ScratchType.DRAFT_TASK, 't1')
    );
    const ws = FakeWebSocket.latest();
    expect(ws.url).toBe('/api/scratch/DRAFT_TASK/t1/stream/ws');
    expect(result.current.isLoading).toBe(true);

    ws.open();
    ws.send({
      JsonPatch: [{ op: 'replace', path: '/scratch', value: scratch() }],
    });
    ws.send({ Ready: true });
    expect(result.current.isLoading).toBe(false);
    expect(result.current.isConnected).toBe(true);
    expect(result.current.scratch?.payload).toEqual({
      type: 'DRAFT_TASK',
      data: 'hello',
    });

    ws.send({
      JsonPatch: [
        { op: 'replace', path: '/scratch', value: scratch({ deleted: true }) },
      ],
    });
    expect(result.current.scratch).toBeNull();
  });

  it('updates and deletes through the scratch API', async () => {
    const { result } = renderHook(() =>
      useScratch(ScratchType.DRAFT_TASK, 't1')
    );
    const payload = { type: 'DRAFT_TASK', data: 'new' } as const;
    await result.current.updateScratch({ payload });
    await result.current.deleteScratch();

    const calls = fetchMock.mock.calls.map(([url, init]) => [
      url,
      init.method,
      init.body,
    ]);
    expect(calls).toEqual([
      ['/api/scratch/DRAFT_TASK/t1', 'PUT', JSON.stringify({ payload })],
      ['/api/scratch/DRAFT_TASK/t1', 'DELETE', undefined],
    ]);
  });
});
