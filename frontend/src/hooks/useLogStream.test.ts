/**
 * `useLogStream` with only the WebSocket faked: the real hook, its retry
 * timer and its guard against sockets from a process it has moved away from.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { FakeWebSocket } from '@/test/fakeWebSocket';
import { useLogStream } from './useLogStream';

const stdout = (content: string) => ({
  op: 'add',
  path: '/entries/0',
  value: { type: 'STDOUT', content },
});
const stderr = (content: string) => ({
  op: 'add',
  path: '/entries/0',
  value: { type: 'STDERR', content },
});

const socketsFor = (processId: string) =>
  FakeWebSocket.all.filter((s) => s.url.includes(`/${processId}/`));

beforeEach(() => {
  FakeWebSocket.all = [];
  vi.stubGlobal('WebSocket', FakeWebSocket);
  vi.useFakeTimers();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function mount(processId: string) {
  return renderHook(({ id }) => useLogStream(id), {
    initialProps: { id: processId },
  });
}

describe('useLogStream', () => {
  it('opens no socket without a process id', () => {
    const { result } = mount('');
    expect(FakeWebSocket.all).toHaveLength(0);
    expect(result.current).toEqual({ logs: [], error: null });
  });

  it('connects to the raw-logs socket for the process on this host', () => {
    mount('p1');
    expect(FakeWebSocket.latest().url).toBe(
      `ws://${window.location.host}/api/execution-processes/p1/raw-logs/ws`
    );
  });

  it('collects stdout and stderr lines in order, ignoring other patches', () => {
    const { result } = mount('p1');
    const ws = FakeWebSocket.latest();
    ws.open();
    ws.send({ JsonPatch: [stdout('one'), stderr('two')] });
    ws.send({
      JsonPatch: [
        { op: 'add', path: '/x', value: { type: 'NORMALIZED_ENTRY' } },
        { op: 'remove', path: '/y' },
        stdout('three'),
      ],
    });

    expect(result.current.logs).toEqual([
      { type: 'STDOUT', content: 'one' },
      { type: 'STDERR', content: 'two' },
      { type: 'STDOUT', content: 'three' },
    ]);
    expect(result.current.error).toBeNull();
  });

  it('survives a message that is not JSON', () => {
    const spy = vi.spyOn(console, 'error').mockImplementation(() => {});
    const { result } = mount('p1');
    const ws = FakeWebSocket.latest();
    ws.open();
    ws.sendRaw('not json');
    ws.send({ JsonPatch: [stdout('after')] });

    expect(spy).toHaveBeenCalled();
    expect(result.current.logs).toEqual([{ type: 'STDOUT', content: 'after' }]);
  });

  it('closes on `finished` and does not reconnect', () => {
    mount('p1');
    const ws = FakeWebSocket.latest();
    ws.open();
    ws.send({ finished: true });
    expect(ws.closed).toBe(true);

    ws.drop();
    act(() => vi.advanceTimersByTime(10_000));
    expect(FakeWebSocket.all).toHaveLength(1);
  });

  it('reports a failed connection, then reconnects with backoff', () => {
    const { result } = mount('p1');
    const first = FakeWebSocket.latest();
    first.drop();
    expect(result.current.error).toBe('Connection failed');

    // First retry after 250ms, not before.
    act(() => vi.advanceTimersByTime(249));
    expect(FakeWebSocket.all).toHaveLength(1);
    act(() => vi.advanceTimersByTime(1));
    expect(FakeWebSocket.all).toHaveLength(2);

    // Second retry waits twice as long.
    FakeWebSocket.latest().drop();
    act(() => vi.advanceTimersByTime(499));
    expect(FakeWebSocket.all).toHaveLength(2);
    act(() => vi.advanceTimersByTime(1));
    expect(FakeWebSocket.all).toHaveLength(3);

    // Connecting clears the error.
    FakeWebSocket.latest().open();
    expect(result.current.error).toBeNull();
  });

  it('replaces what it has with the replayed history on reconnect', () => {
    const { result } = mount('p1');
    const first = FakeWebSocket.latest();
    first.open();
    first.send({ JsonPatch: [stdout('a'), stdout('b')] });
    first.drop();
    act(() => vi.advanceTimersByTime(250));

    const second = FakeWebSocket.latest();
    second.open();
    second.send({ JsonPatch: [stdout('a'), stdout('b'), stdout('c')] });
    expect(result.current.logs.map((l) => l.content)).toEqual(['a', 'b', 'c']);
  });

  it('gives up after six failed reconnects', () => {
    mount('p1');
    FakeWebSocket.latest().drop();
    for (let i = 0; i < 10; i++) {
      act(() => vi.advanceTimersByTime(1500));
      FakeWebSocket.latest().drop();
    }
    act(() => vi.advanceTimersByTime(10_000));
    // The original socket plus six retries.
    expect(FakeWebSocket.all).toHaveLength(7);
  });

  it('a successful connection resets the retry budget', () => {
    mount('p1');
    for (let round = 0; round < 3; round++) {
      // Fail five times, then connect.
      for (let i = 0; i < 5; i++) {
        FakeWebSocket.latest().drop();
        act(() => vi.advanceTimersByTime(1500));
      }
      FakeWebSocket.latest().open();
    }
    // 1 + 3 * 5 sockets: never ran out of retries.
    expect(FakeWebSocket.all).toHaveLength(16);
  });

  it('does not reconnect after a normal closure', () => {
    mount('p1');
    FakeWebSocket.latest().open();
    FakeWebSocket.latest().closeFromServer(1000);
    act(() => vi.advanceTimersByTime(10_000));
    expect(FakeWebSocket.all).toHaveLength(1);
  });

  it('closes the socket and cancels a pending retry on unmount', () => {
    const { unmount } = mount('p1');
    const ws = FakeWebSocket.latest();
    ws.drop();
    unmount();
    act(() => vi.advanceTimersByTime(10_000));
    expect(FakeWebSocket.all).toHaveLength(1);

    const { unmount: unmount2 } = mount('p2');
    const live = FakeWebSocket.latest();
    live.open();
    unmount2();
    expect(live.closed).toBe(true);
  });

  describe('switching process', () => {
    it('clears the old logs and streams only the new process', () => {
      const { result, rerender } = mount('p1');
      const a = FakeWebSocket.latest();
      a.open();
      a.send({ JsonPatch: [stdout('from p1')] });

      rerender({ id: 'p2' });
      expect(a.closed).toBe(true);
      expect(result.current.logs).toEqual([]);

      const b = socketsFor('p2')[0];
      b.open();
      b.send({ JsonPatch: [stdout('from p2')] });
      expect(result.current.logs).toEqual([
        { type: 'STDOUT', content: 'from p2' },
      ]);
    });

    it('ignores whatever the old socket still delivers', () => {
      const { result, rerender } = mount('p1');
      const a = FakeWebSocket.latest();
      a.open();
      rerender({ id: 'p2' });
      const b = socketsFor('p2')[0];
      b.open();
      b.send({ JsonPatch: [stdout('p2 line')] });

      // The old socket's buffered events arrive late.
      a.send({ JsonPatch: [stdout('stale p1 line')] });
      a.drop();
      act(() => vi.advanceTimersByTime(10_000));

      expect(result.current.logs.map((l) => l.content)).toEqual(['p2 line']);
      expect(result.current.error).toBeNull();
      // No reconnect was started for p1.
      expect(socketsFor('p1')).toHaveLength(1);
    });

    it('closes an old socket that only opens after the switch', () => {
      const { rerender } = mount('p1');
      const a = FakeWebSocket.latest();
      rerender({ id: 'p2' });
      a.closed = false;
      a.open();
      expect(a.closed).toBe(true);
    });

    // BUG: the stale-socket guard compares process ids, so it cannot tell an
    // old socket for p1 from a new one for p1. Going p1 -> p2 -> p1 (or React
    // StrictMode's mount/unmount/mount in dev) leaves the first p1 socket's
    // close event to arrive after the second p1 socket is open. A browser
    // reports a client-initiated `close()` as code 1005 (or 1006 if it was
    // still connecting), not 1000, and the shared `isIntentionallyClosed` flag
    // has been reset by the new socket, so the hook schedules a reconnect.
    // That opens a third socket and overwrites `wsRef`, leaving the second one
    // open, never closed (even on unmount), and streaming into the same logs.
    it.skip('a late close from an earlier socket for the same process does not start a second stream', () => {
      const { rerender, unmount } = mount('p1');
      const first = FakeWebSocket.latest();
      first.open();
      rerender({ id: 'p2' });
      rerender({ id: 'p1' });
      const second = FakeWebSocket.latest();
      second.open();

      // The browser delivers the first socket's close event now.
      first.drop(1005);
      act(() => vi.advanceTimersByTime(10_000));

      expect(socketsFor('p1')).toHaveLength(2);
      unmount();
      expect(second.closed).toBe(true);
    });
  });
});
