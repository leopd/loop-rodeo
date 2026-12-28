import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook } from '@testing-library/react';
import { FakeWebSocket } from '@/test/fakeWebSocket';
import { useDiffSummary } from './useDiffSummary';

beforeEach(() => {
  FakeWebSocket.all = [];
  vi.stubGlobal('WebSocket', FakeWebSocket);
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const diff = (
  path: string,
  additions: number | null,
  deletions: number | null
) => ({
  op: 'add',
  path: `/entries/${path}`,
  value: { type: 'DIFF', content: { newPath: path, additions, deletions } },
});

describe('useDiffSummary', () => {
  it('is all zeros without an attempt', () => {
    const { result } = renderHook(() => useDiffSummary(null));
    expect(result.current).toMatchObject({
      fileCount: 0,
      added: 0,
      deleted: 0,
    });
    expect(FakeWebSocket.all).toHaveLength(0);
  });

  it('totals the stats-only diff stream', () => {
    const { result } = renderHook(() => useDiffSummary('a1'));
    const ws = FakeWebSocket.latest();
    expect(ws.url).toBe('/api/task-attempts/a1/diff/ws?stats_only=true');
    ws.open();
    ws.send({ JsonPatch: [diff('a', 10, 2), diff('b', 3, null)] });
    expect(result.current).toMatchObject({
      fileCount: 2,
      added: 13,
      deleted: 2,
    });
  });
});
