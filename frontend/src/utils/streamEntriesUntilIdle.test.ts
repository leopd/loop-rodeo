import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { streamEntriesUntilIdle } from './streamEntriesUntilIdle';
import type { StreamOptions } from './streamJsonPatchEntries';

/**
 * A stand-in for `streamJsonPatchEntries` that lets a test drive the socket:
 * push batches of entries, finish, or error, and assert that the stream was
 * closed.
 */
const fakeStream = () => {
  const handle = {
    entries: [] as string[],
    closed: false,
    opts: undefined as StreamOptions<string> | undefined,
    push(...entries: string[]) {
      this.entries.push(...entries);
      this.opts?.onEntries?.(this.entries);
    },
    finish() {
      this.opts?.onFinished?.(this.entries);
    },
    fail() {
      this.opts?.onError?.(new Error('socket blew up'));
    },
  };

  const stream = ((_url: string, opts: StreamOptions<string>) => {
    handle.opts = opts;
    return {
      getEntries: () => handle.entries,
      getSnapshot: () => ({ entries: handle.entries }),
      isConnected: () => !handle.closed,
      onChange: () => () => {},
      close: () => {
        handle.closed = true;
      },
    };
    // The real signature is generic; the test only ever uses string entries.
  }) as unknown as Parameters<
    typeof streamEntriesUntilIdle<string>
  >[0]['stream'];

  return { handle, stream };
};

beforeEach(() => {
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
});

describe('streamEntriesUntilIdle', () => {
  it('resolves with every entry when the stream finishes', async () => {
    const { handle, stream } = fakeStream();
    const promise = streamEntriesUntilIdle<string>({
      url: '/ws',
      stallTimeoutMs: 30_000,
      stream,
    });

    handle.push('a', 'b');
    handle.finish();

    await expect(promise).resolves.toEqual({
      entries: ['a', 'b'],
      reason: 'finished',
    });
    expect(handle.closed).toBe(true);
  });

  it('reports entries as they arrive, before the stream ends', async () => {
    const { handle, stream } = fakeStream();
    const seen: string[][] = [];
    const promise = streamEntriesUntilIdle<string>({
      url: '/ws',
      stallTimeoutMs: 30_000,
      stream,
      onEntries: (entries) => seen.push([...entries]),
    });

    handle.push('a');
    handle.push('b');
    expect(seen).toEqual([['a'], ['a', 'b']]);

    handle.finish();
    await promise;
  });

  it('gives up after the stall timeout, keeping what arrived', async () => {
    const { handle, stream } = fakeStream();
    const promise = streamEntriesUntilIdle<string>({
      url: '/ws',
      stallTimeoutMs: 30_000,
      stream,
    });

    handle.push('a', 'b');
    await vi.advanceTimersByTimeAsync(29_999);
    handle.push('c');

    // The batch reset the clock, so the original deadline passes harmlessly.
    await vi.advanceTimersByTimeAsync(29_999);
    expect(handle.closed).toBe(false);

    await vi.advanceTimersByTimeAsync(1);
    await expect(promise).resolves.toEqual({
      entries: ['a', 'b', 'c'],
      reason: 'stalled',
    });
    expect(handle.closed).toBe(true);
  });

  it('gives up on a socket that never says anything at all', async () => {
    const { handle, stream } = fakeStream();
    const promise = streamEntriesUntilIdle<string>({
      url: '/ws',
      stallTimeoutMs: 30_000,
      stream,
    });

    await vi.advanceTimersByTimeAsync(30_000);
    await expect(promise).resolves.toEqual({ entries: [], reason: 'stalled' });
    expect(handle.closed).toBe(true);
  });

  it('resolves with partial entries on a stream error', async () => {
    const { handle, stream } = fakeStream();
    const promise = streamEntriesUntilIdle<string>({
      url: '/ws',
      stallTimeoutMs: 30_000,
      stream,
    });

    handle.push('a');
    handle.fail();

    await expect(promise).resolves.toEqual({
      entries: ['a'],
      reason: 'error',
    });
    expect(handle.closed).toBe(true);
  });

  it('leaves no stall timer running once it has settled', async () => {
    const { handle, stream } = fakeStream();
    const promise = streamEntriesUntilIdle<string>({
      url: '/ws',
      stallTimeoutMs: 30_000,
      stream,
    });

    handle.push('a');
    expect(vi.getTimerCount()).toBe(1);

    handle.finish();
    await promise;
    expect(vi.getTimerCount()).toBe(0);
  });

  describe('abort', () => {
    it('stops reading and hands back what had arrived', async () => {
      const { handle, stream } = fakeStream();
      const abort = new AbortController();
      const promise = streamEntriesUntilIdle<string>({
        url: '/ws',
        stallTimeoutMs: 30_000,
        stream,
        signal: abort.signal,
      });
      handle.push('a');

      abort.abort();

      await expect(promise).resolves.toEqual({
        entries: ['a'],
        reason: 'aborted',
      });
      expect(handle.closed).toBe(true);
      expect(vi.getTimerCount()).toBe(0);
    });

    it('never opens the socket if it is aborted before it starts', async () => {
      const { handle, stream } = fakeStream();
      const abort = new AbortController();
      abort.abort();

      const result = await streamEntriesUntilIdle<string>({
        url: '/ws',
        stallTimeoutMs: 30_000,
        stream,
        signal: abort.signal,
      });

      expect(result).toEqual({ entries: [], reason: 'aborted' });
      expect(handle.opts).toBeUndefined();
      expect(vi.getTimerCount()).toBe(0);
    });

    it('ignores an abort that comes after the stream has finished', async () => {
      const { handle, stream } = fakeStream();
      const abort = new AbortController();
      const promise = streamEntriesUntilIdle<string>({
        url: '/ws',
        stallTimeoutMs: 30_000,
        stream,
        signal: abort.signal,
      });
      handle.push('a');
      handle.finish();

      abort.abort();

      await expect(promise).resolves.toEqual({
        entries: ['a'],
        reason: 'finished',
      });
    });
  });
});
