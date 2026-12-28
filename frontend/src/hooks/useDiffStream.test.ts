/**
 * The real `useDiffStream` on the real `useJsonPatchWsStream`, with only the
 * WebSocket faked.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook } from '@testing-library/react';
import { FakeWebSocket } from '@/test/fakeWebSocket';
import { useDiffStream } from './useDiffStream';

beforeEach(() => {
  FakeWebSocket.all = [];
  vi.stubGlobal('WebSocket', FakeWebSocket);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('useDiffStream', () => {
  it('opens nothing without an attempt, or while disabled', () => {
    renderHook(() => useDiffStream(null, true));
    renderHook(() => useDiffStream('a1', false));
    expect(FakeWebSocket.all).toHaveLength(0);
  });

  it('adds stats_only to the URL only when it is given', () => {
    renderHook(() => useDiffStream('a1', true));
    expect(FakeWebSocket.latest().url).toBe('/api/task-attempts/a1/diff/ws');
    renderHook(() => useDiffStream('a1', true, { statsOnly: false }));
    expect(FakeWebSocket.latest().url).toBe(
      '/api/task-attempts/a1/diff/ws?stats_only=false'
    );
    renderHook(() => useDiffStream('a1', true, { statsOnly: true }));
    expect(FakeWebSocket.latest().url).toBe(
      '/api/task-attempts/a1/diff/ws?stats_only=true'
    );
  });

  it('returns the content of DIFF entries only', () => {
    const { result } = renderHook(() => useDiffStream('a1', true));
    const ws = FakeWebSocket.latest();
    ws.open();
    ws.send({
      JsonPatch: [
        {
          op: 'add',
          path: '/entries/src~1a.ts',
          value: { type: 'DIFF', content: { newPath: 'src/a.ts' } },
        },
        {
          op: 'add',
          path: '/entries/other',
          value: { type: 'STDOUT', content: 'noise' },
        },
      ],
    });
    ws.send({ Ready: true });

    expect(result.current.isInitialized).toBe(true);
    expect(result.current.diffs).toEqual([{ newPath: 'src/a.ts' }]);

    ws.send({ JsonPatch: [{ op: 'remove', path: '/entries/src~1a.ts' }] });
    expect(result.current.diffs).toEqual([]);
  });
});
