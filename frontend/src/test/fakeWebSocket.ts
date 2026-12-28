import { act } from '@testing-library/react';

/**
 * A stand-in for the browser `WebSocket`, for hooks that open one.
 * Install with `vi.stubGlobal('WebSocket', FakeWebSocket)` and reset
 * `FakeWebSocket.all` in `beforeEach`. Every socket constructed is kept in
 * `all`, so a test can drive an old socket after the hook has moved on and
 * check that what it delivers is ignored.
 *
 * The "server side" methods wrap the handler call in `act`, so state updates
 * land before the next assertion.
 */
export class FakeWebSocket {
  static all: FakeWebSocket[] = [];

  onopen: (() => void) | null = null;
  onmessage: ((e: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  onclose: ((e: { code: number; wasClean: boolean }) => void) | null = null;
  closed = false;
  closeCode: number | undefined;

  constructor(public url: string) {
    FakeWebSocket.all.push(this);
  }

  /** Called by the hook. Records the close; does not fire `onclose`. */
  close(code?: number) {
    this.closed = true;
    this.closeCode = code;
  }

  // ---- server side ----

  open() {
    act(() => this.onopen?.());
  }

  send(msg: unknown) {
    this.sendRaw(JSON.stringify(msg));
  }

  sendRaw(data: string) {
    act(() => this.onmessage?.({ data }));
  }

  /** The connection drops: an error, then an abnormal close. */
  drop(code = 1006) {
    act(() => {
      this.onerror?.();
      this.onclose?.({ code, wasClean: false });
    });
  }

  /** The server closes the connection cleanly. */
  closeFromServer(code = 1000) {
    act(() => this.onclose?.({ code, wasClean: true }));
  }

  static latest(): FakeWebSocket {
    const ws = FakeWebSocket.all.at(-1);
    if (!ws) throw new Error('no WebSocket has been opened');
    return ws;
  }
}
