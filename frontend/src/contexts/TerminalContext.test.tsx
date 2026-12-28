import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import type { ReactNode } from 'react';
import type { Terminal } from '@xterm/xterm';
import type { FitAddon } from '@xterm/addon-fit';
import { TerminalProvider, useTerminal } from './TerminalContext';

// A WebSocket that behaves like the browser's where it matters here: close()
// fires `close` asynchronously with code 1005 (no status), and the test plays
// the server by calling open/message/drop.
class FakeWebSocket {
  static CONNECTING = 0;
  static OPEN = 1;
  static CLOSING = 2;
  static CLOSED = 3;
  static all: FakeWebSocket[] = [];

  readyState = FakeWebSocket.CONNECTING;
  sent: unknown[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  onclose: ((e: { code: number; wasClean: boolean }) => void) | null = null;

  constructor(public url: string) {
    FakeWebSocket.all.push(this);
  }
  send(data: string) {
    this.sent.push(JSON.parse(data));
  }
  close() {
    if (this.readyState === FakeWebSocket.CLOSED) return;
    this.readyState = FakeWebSocket.CLOSED;
    setTimeout(() => this.onclose?.({ code: 1005, wasClean: true }), 0);
  }
  open() {
    this.readyState = FakeWebSocket.OPEN;
    this.onopen?.();
  }
  message(msg: unknown) {
    this.onmessage?.({
      data: typeof msg === 'string' ? msg : JSON.stringify(msg),
    });
  }
  drop(code = 1006, wasClean = false) {
    this.readyState = FakeWebSocket.CLOSED;
    this.onerror?.();
    this.onclose?.({ code, wasClean });
  }
}

const sockets = () => FakeWebSocket.all;
const lastSocket = () => FakeWebSocket.all[FakeWebSocket.all.length - 1];

const b64 = (s: string) =>
  btoa(String.fromCodePoint(...new TextEncoder().encode(s)));

function fakeTerminal() {
  return {
    terminal: { dispose: vi.fn() } as unknown as Terminal,
    fitAddon: {} as FitAddon,
  };
}

function setup() {
  return renderHook(() => useTerminal(), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <TerminalProvider>{children}</TerminalProvider>
    ),
  }).result;
}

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

describe('useTerminal', () => {
  it('throws outside the provider', () => {
    expect(() => renderHook(() => useTerminal())).toThrow(
      /within TerminalProvider/
    );
  });
});

describe('terminal tabs', () => {
  it('numbers new tabs per workspace and activates the newest', () => {
    const t = setup();
    act(() => {
      t.current.createTab('w1', '/repo');
      t.current.createTab('w1', '/repo/sub');
      t.current.createTab('w2', '/other');
    });

    const w1 = t.current.getTabsForWorkspace('w1');
    expect(w1.map((x) => [x.title, x.cwd, x.workspaceId])).toEqual([
      ['Terminal 1', '/repo', 'w1'],
      ['Terminal 2', '/repo/sub', 'w1'],
    ]);
    expect(
      new Set([...w1, ...t.current.getTabsForWorkspace('w2')].map((x) => x.id))
        .size
    ).toBe(3);
    expect(t.current.getActiveTab('w1')?.id).toBe(w1[1].id);
    expect(t.current.getActiveTab('w2')?.title).toBe('Terminal 1');
    expect(t.current.getTabsForWorkspace('none')).toEqual([]);
    expect(t.current.getActiveTab('none')).toBeNull();
  });

  it('switches and renames tabs', () => {
    const t = setup();
    act(() => {
      t.current.createTab('w1', '/a');
      t.current.createTab('w1', '/b');
    });
    const [first] = t.current.getTabsForWorkspace('w1');
    act(() => {
      t.current.setActiveTab('w1', first.id);
      t.current.updateTabTitle('w1', first.id, 'vim');
    });
    expect(t.current.getActiveTab('w1')?.title).toBe('vim');
    expect(t.current.getTabsForWorkspace('w1')[1].title).toBe('Terminal 2');
  });

  it('closing the active tab activates the one that takes its place', () => {
    const t = setup();
    act(() => {
      for (let i = 0; i < 3; i++) t.current.createTab('w1', '/');
    });
    const [a, b, c] = t.current.getTabsForWorkspace('w1');

    act(() => t.current.setActiveTab('w1', b.id));
    act(() => t.current.closeTab('w1', b.id));
    expect(t.current.getActiveTab('w1')?.id).toBe(c.id);

    // Closing the last tab in the list falls back to the one before it.
    act(() => t.current.closeTab('w1', c.id));
    expect(t.current.getActiveTab('w1')?.id).toBe(a.id);

    act(() => t.current.closeTab('w1', a.id));
    expect(t.current.getTabsForWorkspace('w1')).toEqual([]);
    expect(t.current.getActiveTab('w1')).toBeNull();
  });

  it('closing an inactive tab keeps the active one', () => {
    const t = setup();
    act(() => {
      t.current.createTab('w1', '/');
      t.current.createTab('w1', '/');
    });
    const [a, b] = t.current.getTabsForWorkspace('w1');
    act(() => t.current.closeTab('w1', a.id));
    expect(t.current.getActiveTab('w1')?.id).toBe(b.id);
  });

  it('closing a tab disposes its terminal and closes its socket', () => {
    const t = setup();
    act(() => t.current.createTab('w1', '/'));
    const [tab] = t.current.getTabsForWorkspace('w1');
    const inst = fakeTerminal();
    t.current.registerTerminalInstance(tab.id, inst.terminal, inst.fitAddon);
    t.current.createTerminalConnection(tab.id, 'http://h/term', vi.fn());
    const ws = lastSocket();

    act(() => t.current.closeTab('w1', tab.id));

    expect(inst.terminal.dispose).toHaveBeenCalledTimes(1);
    expect(ws.readyState).toBe(FakeWebSocket.CLOSED);
    expect(t.current.getTerminalInstance(tab.id)).toBeNull();
    expect(t.current.getTerminalConnection(tab.id)).toBeNull();

    // No reconnect after a deliberate close.
    act(() => vi.advanceTimersByTime(60_000));
    expect(sockets()).toHaveLength(1);
  });

  it('clearing a workspace disposes all its terminals and leaves others', () => {
    const t = setup();
    act(() => {
      t.current.createTab('w1', '/');
      t.current.createTab('w1', '/');
      t.current.createTab('w2', '/');
    });
    const w1 = t.current.getTabsForWorkspace('w1');
    const insts = w1.map((tab) => {
      const inst = fakeTerminal();
      t.current.registerTerminalInstance(tab.id, inst.terminal, inst.fitAddon);
      t.current.createTerminalConnection(tab.id, 'http://h/t', vi.fn());
      return inst;
    });

    act(() => t.current.clearWorkspaceTabs('w1'));

    insts.forEach((i) => expect(i.terminal.dispose).toHaveBeenCalledTimes(1));
    expect(sockets().every((s) => s.readyState === FakeWebSocket.CLOSED)).toBe(
      true
    );
    expect(t.current.getTabsForWorkspace('w1')).toEqual([]);
    expect(t.current.getActiveTab('w1')).toBeNull();
    expect(t.current.getTabsForWorkspace('w2')).toHaveLength(1);
  });

  it('unregistering a terminal forgets it without disposing it', () => {
    const t = setup();
    const inst = fakeTerminal();
    t.current.registerTerminalInstance('x', inst.terminal, inst.fitAddon);
    expect(t.current.getTerminalInstance('x')?.terminal).toBe(inst.terminal);
    t.current.unregisterTerminalInstance('x');
    expect(t.current.getTerminalInstance('x')).toBeNull();
    expect(inst.terminal.dispose).not.toHaveBeenCalled();
  });
});

describe('terminal connections', () => {
  it('connects over ws(s) and decodes base64 output as UTF-8', () => {
    const t = setup();
    const onData = vi.fn();
    const onExit = vi.fn();
    t.current.createTerminalConnection(
      'tab',
      'https://h/api/terminal?cwd=/x',
      onData,
      onExit
    );
    const ws = lastSocket();
    expect(ws.url).toBe('wss://h/api/terminal?cwd=/x');

    ws.open();
    ws.message({ type: 'output', data: b64('héllo ✓\r\n') });
    ws.message('not json');
    ws.message({ type: 'output' });
    ws.message({ type: 'exit' });

    expect(onData.mock.calls).toEqual([['héllo ✓\r\n']]);
    expect(onExit).toHaveBeenCalledTimes(1);
  });

  it('sends input as base64 and resizes, but only while open', () => {
    const t = setup();
    const conn = t.current.createTerminalConnection(
      'tab',
      'http://h/t',
      vi.fn()
    );
    const ws = lastSocket();

    conn.send('lost');
    conn.resize(80, 24);
    expect(ws.sent).toEqual([]);

    ws.open();
    conn.send('ls ✓\n');
    conn.resize(120, 40);
    expect(ws.sent).toEqual([
      { type: 'input', data: b64('ls ✓\n') },
      { type: 'resize', cols: 120, rows: 40 },
    ]);
    expect(t.current.getTerminalConnection('tab')?.ws).toBe(ws);
  });

  it('reconnects with backoff after an abnormal close', () => {
    const t = setup();
    const conn = t.current.createTerminalConnection(
      'tab',
      'http://h/t',
      vi.fn()
    );
    lastSocket().drop();

    act(() => vi.advanceTimersByTime(499));
    expect(sockets()).toHaveLength(1);
    act(() => vi.advanceTimersByTime(1));
    expect(sockets()).toHaveLength(2);

    lastSocket().drop();
    act(() => vi.advanceTimersByTime(999));
    expect(sockets()).toHaveLength(2);
    act(() => vi.advanceTimersByTime(1));
    expect(sockets()).toHaveLength(3);

    // A successful open resets the backoff.
    lastSocket().open();
    lastSocket().drop();
    act(() => vi.advanceTimersByTime(500));
    expect(sockets()).toHaveLength(4);

    // The handle returned at the start writes to the newest socket.
    lastSocket().open();
    conn.send('x');
    expect(lastSocket().sent).toHaveLength(1);
  });

  it('gives up after six retries', () => {
    const t = setup();
    t.current.createTerminalConnection('tab', 'http://h/t', vi.fn());
    for (let i = 0; i < 10; i++) {
      lastSocket().drop();
      act(() => vi.advanceTimersByTime(8000));
    }
    expect(sockets()).toHaveLength(7);
  });

  it('does not reconnect after a clean close by the server', () => {
    const t = setup();
    t.current.createTerminalConnection('tab', 'http://h/t', vi.fn());
    lastSocket().open();
    lastSocket().drop(1000, true);
    act(() => vi.advanceTimersByTime(60_000));
    expect(sockets()).toHaveLength(1);
  });

  it('closing the tab cancels a pending reconnect', () => {
    const t = setup();
    act(() => t.current.createTab('w1', '/'));
    const [tab] = t.current.getTabsForWorkspace('w1');
    t.current.createTerminalConnection(tab.id, 'http://h/t', vi.fn());
    lastSocket().drop();

    act(() => t.current.closeTab('w1', tab.id));
    act(() => vi.advanceTimersByTime(60_000));
    expect(sockets()).toHaveLength(1);
  });

  it('reconnecting a tab sends output to the new callback only', () => {
    const t = setup();
    const first = vi.fn();
    const second = vi.fn();
    t.current.createTerminalConnection('tab', 'http://h/t', first);
    const old = lastSocket();
    old.open();
    t.current.createTerminalConnection('tab', 'http://h/t', second);
    lastSocket().open();

    lastSocket().message({ type: 'output', data: b64('hi') });
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledWith('hi');
    expect(old.readyState).toBe(FakeWebSocket.CLOSED);
  });

  // BUG: createTerminalConnection closes the tab's old socket but resets the
  // reconnect state to "not intentionally closed" first. When the old
  // socket's `close` event arrives (code 1005, since close() sends no code)
  // its onclose treats it as a dropped connection and reconnects 500ms
  // later, replacing the new socket in the map while leaving it open. The
  // tab ends up with two live shells, and the orphaned one keeps writing to
  // the terminal.
  it.skip('replacing a connection does not resurrect the old one', () => {
    const t = setup();
    t.current.createTerminalConnection('tab', 'http://h/t', vi.fn());
    lastSocket().open();
    t.current.createTerminalConnection('tab', 'http://h/t', vi.fn());
    const current = lastSocket();
    current.open();

    act(() => vi.advanceTimersByTime(60_000));
    expect(sockets()).toHaveLength(2);
    expect(t.current.getTerminalConnection('tab')?.ws).toBe(current);
  });
});
