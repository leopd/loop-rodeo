import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { streamJsonPatchEntries } from './streamJsonPatchEntries';

/** Just enough of a WebSocket for the stream to drive, and a test to steer. */
class FakeWebSocket extends EventTarget {
  static last: FakeWebSocket | null = null;
  closedByClient = false;

  constructor(public url: string) {
    super();
    FakeWebSocket.last = this;
  }

  /** The client closing the socket; the browser then reports it closed. */
  close() {
    this.closedByClient = true;
    this.dispatchEvent(new Event('close'));
  }

  // --- what the server side can do ---
  message(payload: unknown) {
    this.dispatchEvent(
      new MessageEvent('message', { data: JSON.stringify(payload) })
    );
  }
  add(index: number, value: string) {
    this.message({
      JsonPatch: [{ op: 'add', path: `/entries/${index}`, value }],
    });
  }
  finish() {
    this.message({ finished: true });
  }
  /** A clean close: no error event, just the socket going away. */
  serverClose() {
    this.dispatchEvent(new Event('close'));
  }
  /** A dropped connection: the browser raises `error`, then `close`. */
  drop() {
    this.dispatchEvent(new Event('error'));
    this.dispatchEvent(new Event('close'));
  }
}

const socket = () => {
  if (!FakeWebSocket.last) throw new Error('no socket was opened');
  return FakeWebSocket.last;
};

beforeEach(() => {
  FakeWebSocket.last = null;
  vi.stubGlobal('WebSocket', FakeWebSocket);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('streamJsonPatchEntries', () => {
  it('applies patches and reports the entries so far', () => {
    const onEntries = vi.fn();
    streamJsonPatchEntries<string>('/logs/ws', { onEntries });

    socket().add(0, 'one');
    socket().add(1, 'two');

    expect(onEntries).toHaveBeenLastCalledWith(['one', 'two']);
  });

  it('reports the final entries once, when the stream finishes', () => {
    const onFinished = vi.fn();
    const onError = vi.fn();
    streamJsonPatchEntries<string>('/logs/ws', { onFinished, onError });

    socket().add(0, 'one');
    socket().finish();

    expect(onFinished).toHaveBeenCalledTimes(1);
    expect(onFinished).toHaveBeenCalledWith(['one']);
    // Finishing closes the socket; that close is not a failure.
    expect(socket().closedByClient).toBe(true);
    expect(onError).not.toHaveBeenCalled();
  });

  it('reports an error when the server closes before finishing', () => {
    // A restart, or a proxy timing the socket out, closes cleanly: no `error`
    // event at all. Left unreported, the caller waits on a stream that will
    // never say anything again — a running agent whose output simply stops.
    const onError = vi.fn();
    const onFinished = vi.fn();
    streamJsonPatchEntries<string>('/logs/ws', { onError, onFinished });
    socket().add(0, 'one');

    socket().serverClose();

    expect(onError).toHaveBeenCalledTimes(1);
    expect(onFinished).not.toHaveBeenCalled();
  });

  it('reports a dropped connection once, not once per event', () => {
    const onError = vi.fn();
    streamJsonPatchEntries<string>('/logs/ws', { onError });

    socket().drop();

    expect(onError).toHaveBeenCalledTimes(1);
  });

  it('stays quiet when the caller closes the stream', () => {
    const onError = vi.fn();
    const controller = streamJsonPatchEntries<string>('/logs/ws', { onError });
    socket().add(0, 'one');

    controller.close();

    expect(onError).not.toHaveBeenCalled();
    expect(controller.isConnected()).toBe(false);
  });

  it('stops notifying after the caller closes the stream', () => {
    const onEntries = vi.fn();
    const controller = streamJsonPatchEntries<string>('/logs/ws', {
      onEntries,
    });
    socket().add(0, 'one');
    controller.close();

    socket().add(1, 'late');

    expect(onEntries).toHaveBeenCalledTimes(1);
  });
});
