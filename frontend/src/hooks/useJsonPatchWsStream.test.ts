/**
 * The generic JSON-Patch WebSocket stream behind the task board, the process
 * list, diffs and scratches. Only the WebSocket is faked.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import type { Operation } from 'rfc6902';
import { FakeWebSocket } from '@/test/fakeWebSocket';
import { useJsonPatchWsStream } from './useJsonPatchWsStream';

type State = { items: Record<string, { n: number }> };
const initial = (): State => ({ items: {} });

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

type Props = {
  endpoint: string | undefined;
  enabled: boolean;
  options?: Parameters<typeof useJsonPatchWsStream<State>>[3];
};

function mount(props: Props) {
  return renderHook(
    (p: Props) =>
      useJsonPatchWsStream<State>(p.endpoint, p.enabled, initial, p.options),
    { initialProps: props }
  );
}

const put = (id: string, n: number) => ({
  JsonPatch: [{ op: 'add', path: `/items/${id}`, value: { n } }],
});

describe('useJsonPatchWsStream', () => {
  it('stays idle while disabled or without an endpoint', () => {
    const { result, rerender } = mount({ endpoint: '/api/x', enabled: false });
    rerender({ endpoint: undefined, enabled: true });
    expect(FakeWebSocket.all).toHaveLength(0);
    expect(result.current).toEqual({
      data: undefined,
      isConnected: false,
      isInitialized: false,
      error: null,
    });
  });

  it('turns an http(s) endpoint into a ws(s) one and leaves paths alone', () => {
    mount({ endpoint: 'https://host/api/x', enabled: true });
    expect(FakeWebSocket.latest().url).toBe('wss://host/api/x');
    cleanup();
    mount({ endpoint: '/api/y', enabled: true });
    expect(FakeWebSocket.latest().url).toBe('/api/y');
  });

  it('applies patches, then reports Ready', () => {
    const { result } = mount({ endpoint: '/api/x', enabled: true });
    const ws = FakeWebSocket.latest();
    ws.open();
    expect(result.current.isConnected).toBe(true);

    ws.send(put('a', 1));
    expect(result.current.isInitialized).toBe(false);
    ws.send({ Ready: true });
    ws.send(put('b', 2));
    ws.send({
      JsonPatch: [{ op: 'replace', path: '/items/a', value: { n: 10 } }],
    });

    expect(result.current.isInitialized).toBe(true);
    expect(result.current.data).toEqual({
      items: { a: { n: 10 }, b: { n: 2 } },
    });
  });

  it('keeps unchanged parts of the data referentially stable', () => {
    const { result } = mount({ endpoint: '/api/x', enabled: true });
    const ws = FakeWebSocket.latest();
    ws.open();
    ws.send(put('a', 1));
    const a = result.current.data!.items.a;
    ws.send(put('b', 2));
    expect(result.current.data!.items.a).toBe(a);
  });

  it('runs injectInitialEntry once on the initial data, and filters patches', () => {
    const injectInitialEntry = vi.fn((d: State) => {
      d.items.seed = { n: 0 };
    });
    const deduplicatePatches = vi.fn((ops: Operation[]) =>
      ops.filter((op) => op.path !== '/items/skip')
    );
    const options = { injectInitialEntry, deduplicatePatches };
    const { result } = mount({ endpoint: '/api/x', enabled: true, options });
    const ws = FakeWebSocket.latest();
    ws.open();
    ws.send({
      JsonPatch: [
        { op: 'add', path: '/items/skip', value: { n: 9 } },
        { op: 'add', path: '/items/keep', value: { n: 1 } },
      ],
    });
    // A message whose patches are all filtered out changes nothing.
    const before = result.current.data;
    ws.send({ JsonPatch: [{ op: 'add', path: '/items/skip', value: {} }] });

    expect(injectInitialEntry).toHaveBeenCalledTimes(1);
    expect(result.current.data).toBe(before);
    expect(result.current.data).toEqual({
      items: { seed: { n: 0 }, keep: { n: 1 } },
    });
  });

  it('reports a message it cannot process', () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { result } = mount({ endpoint: '/api/x', enabled: true });
    const ws = FakeWebSocket.latest();
    ws.open();
    ws.sendRaw('{not json');
    expect(result.current.error).toBe('Failed to process stream update');
  });

  it('treats `finished` as the end: closes and never reconnects', () => {
    const { result } = mount({ endpoint: '/api/x', enabled: true });
    const ws = FakeWebSocket.latest();
    ws.open();
    ws.send(put('a', 1));
    ws.send({ finished: true });

    expect(ws.closed).toBe(true);
    expect(ws.closeCode).toBe(1000);
    expect(result.current.isConnected).toBe(false);
    // The data streamed so far stays.
    expect(result.current.data).toEqual({ items: { a: { n: 1 } } });

    ws.drop();
    act(() => vi.advanceTimersByTime(60_000));
    expect(FakeWebSocket.all).toHaveLength(1);
  });

  it('does not reconnect after a clean close', () => {
    mount({ endpoint: '/api/x', enabled: true });
    FakeWebSocket.latest().open();
    FakeWebSocket.latest().closeFromServer(1000);
    act(() => vi.advanceTimersByTime(60_000));
    expect(FakeWebSocket.all).toHaveLength(1);
  });

  it('reconnects after a drop with backoff of 1s, 2s, 4s, 8s, 8s', () => {
    const { result } = mount({ endpoint: '/api/x', enabled: true });
    FakeWebSocket.latest().drop();
    expect(result.current.error).toBe('Connection failed');
    expect(result.current.isConnected).toBe(false);

    for (const delay of [1000, 2000, 4000, 8000, 8000]) {
      const count = FakeWebSocket.all.length;
      act(() => vi.advanceTimersByTime(delay - 1));
      expect(FakeWebSocket.all).toHaveLength(count);
      act(() => vi.advanceTimersByTime(1));
      expect(FakeWebSocket.all).toHaveLength(count + 1);
      FakeWebSocket.latest().drop();
    }
  });

  it('a successful reconnect resets the backoff and the error', () => {
    const { result } = mount({ endpoint: '/api/x', enabled: true });
    FakeWebSocket.latest().drop();
    act(() => vi.advanceTimersByTime(1000));
    FakeWebSocket.latest().drop();
    act(() => vi.advanceTimersByTime(2000));
    FakeWebSocket.latest().open();
    expect(result.current.error).toBeNull();

    FakeWebSocket.latest().drop();
    const count = FakeWebSocket.all.length;
    act(() => vi.advanceTimersByTime(1000));
    expect(FakeWebSocket.all).toHaveLength(count + 1);
  });

  it('rebuilds from the replayed snapshot after a reconnect', () => {
    const { result } = mount({ endpoint: '/api/x', enabled: true });
    const first = FakeWebSocket.latest();
    first.open();
    first.send(put('gone', 1));
    first.drop();
    act(() => vi.advanceTimersByTime(1000));

    const second = FakeWebSocket.latest();
    second.open();
    second.send(put('a', 1));
    expect(result.current.data).toEqual({ items: { a: { n: 1 } } });
  });

  it('disabling closes the socket, cancels a retry and resets state', () => {
    const { result, rerender } = mount({ endpoint: '/api/x', enabled: true });
    const ws = FakeWebSocket.latest();
    ws.open();
    ws.send(put('a', 1));
    ws.send({ Ready: true });

    rerender({ endpoint: '/api/x', enabled: false });
    expect(ws.closed).toBe(true);
    expect(result.current).toEqual({
      data: undefined,
      isConnected: false,
      isInitialized: false,
      error: null,
    });

    // A drop on a socket that has a pending retry, then disable.
    rerender({ endpoint: '/api/x', enabled: true });
    FakeWebSocket.latest().drop();
    rerender({ endpoint: '/api/x', enabled: false });
    const count = FakeWebSocket.all.length;
    act(() => vi.advanceTimersByTime(60_000));
    expect(FakeWebSocket.all).toHaveLength(count);
  });

  it('a new endpoint gets a fresh socket, and the old one is ignored', () => {
    const { result, rerender } = mount({ endpoint: '/api/a', enabled: true });
    const a = FakeWebSocket.latest();
    a.open();
    a.send(put('a1', 1));

    rerender({ endpoint: '/api/b', enabled: true });
    expect(a.closed).toBe(true);
    // Nothing of the old stream's data while the new one loads.
    expect(result.current.data).toBeUndefined();

    const b = FakeWebSocket.latest();
    expect(b.url).toBe('/api/b');
    b.open();
    b.send(put('b1', 1));

    // Late events from the old socket change nothing and start no retry.
    a.send(put('stale', 1));
    a.drop();
    act(() => vi.advanceTimersByTime(60_000));

    expect(result.current.data).toEqual({ items: { b1: { n: 1 } } });
    expect(result.current.error).toBeNull();
    expect(FakeWebSocket.all.filter((s) => s.url === '/api/a')).toHaveLength(1);
  });

  it('closes the socket on unmount', () => {
    const { unmount } = mount({ endpoint: '/api/x', enabled: true });
    const ws = FakeWebSocket.latest();
    ws.open();
    unmount();
    expect(ws.closed).toBe(true);
    ws.drop();
    act(() => vi.advanceTimersByTime(60_000));
    expect(FakeWebSocket.all).toHaveLength(1);
  });
});
