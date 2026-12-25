import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createElement } from 'react';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { useModelDiscoveryRun } from './useModelDiscoveryRun';

// A WebSocket stand-in. jsdom provides the class but cannot connect, so the
// socket is faked at the global level and driven by hand — that is the only way
// to exercise the ordering cases that matter (a summary arriving after logs, a
// close without a terminal event, an unknown frame from a newer server).
class MockSocket {
  static instances: MockSocket[] = [];
  onmessage: ((e: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;

  constructor(public url: string) {
    MockSocket.instances.push(this);
  }

  close() {
    this.closed = true;
  }

  /** Server -> client frame. */
  emit(payload: unknown) {
    this.onmessage?.({
      data: typeof payload === 'string' ? payload : JSON.stringify(payload),
    });
  }

  static latest() {
    const socket = MockSocket.instances.at(-1);
    if (!socket) throw new Error('no socket was opened');
    return socket;
  }
}

const applyMock = vi.fn();
const discardMock = vi.fn();

vi.mock('@/lib/api', () => ({
  configApi: {
    getModelDiscoveryStreamUrl: () => '/api/agents/models/discover/ws',
    applyDiscoveredModels: (runId: string) => applyMock(runId),
    discardDiscoveredModels: (runId: string) => discardMock(runId),
  },
}));

function wrapper({ children }: { children: React.ReactNode }) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, retryDelay: 0 } },
  });
  return createElement(QueryClientProvider, { client }, children);
}

const SUMMARY = {
  run_id: 'run-42',
  agents: [],
  total_added: 3,
  total_removed: 0,
  total_unchanged: 10,
  is_noop: false,
  backup_path: '/data/models_cache.20261008T033728Z.json',
};

beforeEach(() => {
  MockSocket.instances = [];
  vi.stubGlobal('WebSocket', MockSocket);
  applyMock.mockReset().mockResolvedValue(SUMMARY);
  discardMock.mockReset().mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('useModelDiscoveryRun', () => {
  it('opens a websocket on start and accumulates streamed log lines', async () => {
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });

    act(() => result.current.start());
    expect(result.current.phase).toBe('running');
    expect(MockSocket.latest().url).toMatch(
      /^wss?:\/\/.*\/api\/agents\/models\/discover\/ws$/
    );

    act(() => {
      MockSocket.latest().emit({
        type: 'log',
        level: 'info',
        message: 'CLAUDE_CODE: probing…',
      });
      MockSocket.latest().emit({
        type: 'log',
        level: 'warn',
        message: 'CURSOR_AGENT: not logged in',
      });
    });

    await waitFor(() => expect(result.current.log).toHaveLength(2));
    expect(result.current.log[1].level).toBe('warn');
    expect(result.current.phase).toBe('running');
  });

  it('asks for confirmation once the summary arrives', async () => {
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());
    act(() => MockSocket.latest().emit({ type: 'summary', ...SUMMARY }));

    await waitFor(() =>
      expect(result.current.phase).toBe('awaiting-confirmation')
    );
    expect(result.current.summary?.run_id).toBe('run-42');
    // Critically, nothing has been applied yet.
    expect(applyMock).not.toHaveBeenCalled();
  });

  it('applies with the run id and reports the backup path', async () => {
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());
    act(() => MockSocket.latest().emit({ type: 'summary', ...SUMMARY }));
    await waitFor(() =>
      expect(result.current.phase).toBe('awaiting-confirmation')
    );

    await act(() => result.current.accept());

    expect(applyMock).toHaveBeenCalledWith('run-42');
    await waitFor(() => expect(result.current.phase).toBe('idle'));
    // The path to revert with has to end up somewhere the user can read it.
    expect(result.current.log.at(-1)?.message).toContain(
      '/data/models_cache.20261008T033728Z.json'
    );
  });

  it('refetches every query that feeds a model list after applying', async () => {
    // Without this the applied models are on disk and live in the backend but
    // the open page keeps showing the old list until the user reloads.
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false, retryDelay: 0 } },
    });
    const invalidate = vi.spyOn(client, 'invalidateQueries');
    const { result } = renderHook(() => useModelDiscoveryRun(), {
      wrapper: ({ children }: { children: React.ReactNode }) =>
        createElement(QueryClientProvider, { client }, children),
    });
    act(() => result.current.start());
    act(() => MockSocket.latest().emit({ type: 'summary', ...SUMMARY }));
    await waitFor(() =>
      expect(result.current.phase).toBe('awaiting-confirmation')
    );

    await act(() => result.current.accept());

    const keys = invalidate.mock.calls.map(([arg]) =>
      JSON.stringify(arg?.queryKey)
    );
    // The variant selector reads executors off `user-system`.
    expect(keys).toContain(JSON.stringify(['user-system']));
    expect(keys).toContain(JSON.stringify(['discoveredModels']));
    expect(keys).toContain(JSON.stringify(['profiles']));
  });

  it('surfaces an apply failure instead of claiming success', async () => {
    // The server rejects a stale run id. Silently returning to idle would imply
    // the new models were written when they were not.
    applyMock.mockRejectedValue(
      new Error('that discovery run is no longer current')
    );
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());
    act(() => MockSocket.latest().emit({ type: 'summary', ...SUMMARY }));
    await waitFor(() =>
      expect(result.current.phase).toBe('awaiting-confirmation')
    );

    await act(() => result.current.accept());

    await waitFor(() => expect(result.current.phase).toBe('failed'));
    expect(result.current.error).toMatch(/no longer current/);
  });

  it('discards without applying', async () => {
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());
    act(() => MockSocket.latest().emit({ type: 'summary', ...SUMMARY }));
    await waitFor(() =>
      expect(result.current.phase).toBe('awaiting-confirmation')
    );

    await act(() => result.current.discard());

    expect(discardMock).toHaveBeenCalledWith('run-42');
    expect(applyMock).not.toHaveBeenCalled();
    await waitFor(() => expect(result.current.phase).toBe('idle'));
    expect(result.current.summary).toBeNull();
  });

  it('still clears local state when the discard request fails', async () => {
    // Discarding is advisory — the pending run is replaced by the next one
    // regardless — so a failed request must not trap the UI in a dialog.
    discardMock.mockRejectedValue(new Error('offline'));
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());
    act(() => MockSocket.latest().emit({ type: 'summary', ...SUMMARY }));
    await waitFor(() =>
      expect(result.current.phase).toBe('awaiting-confirmation')
    );

    await act(() => result.current.discard());

    await waitFor(() => expect(result.current.phase).toBe('idle'));
    expect(result.current.summary).toBeNull();
  });

  it('fails the run when the socket closes without a terminal event', async () => {
    // Server crash or dropped connection mid-probe. Spinning forever is the
    // worst outcome; the user needs to know to retry.
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());
    act(() => MockSocket.latest().onclose?.());

    await waitFor(() => expect(result.current.phase).toBe('failed'));
    expect(result.current.error).toMatch(/connection closed/i);
  });

  it('does not clobber a finished run when the socket closes normally', async () => {
    // Closing right after the summary is the healthy path.
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());
    act(() => MockSocket.latest().emit({ type: 'summary', ...SUMMARY }));
    await waitFor(() =>
      expect(result.current.phase).toBe('awaiting-confirmation')
    );

    act(() => MockSocket.latest().onclose?.());

    expect(result.current.phase).toBe('awaiting-confirmation');
    expect(result.current.summary?.run_id).toBe('run-42');
  });

  it('propagates a server-reported failure', async () => {
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());
    act(() =>
      MockSocket.latest().emit({ type: 'failed', message: 'probe exploded' })
    );

    await waitFor(() => expect(result.current.phase).toBe('failed'));
    expect(result.current.error).toBe('probe exploded');
  });

  // ---------------------------------------------------------------------
  // Divergence: a newer or older server on the other end of the socket
  // ---------------------------------------------------------------------

  it('ignores frame types it does not understand', async () => {
    // A newer backend adding an event type must not break an older frontend
    // mid-run; the run should continue to its real terminal event.
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());

    act(() => {
      MockSocket.latest().emit({ type: 'progress', percent: 40 });
      MockSocket.latest().emit({ type: 'agent_started', executor: 'CODEX' });
      MockSocket.latest().emit({ type: 'log', level: 'info', message: 'ok' });
    });

    await waitFor(() => expect(result.current.log).toHaveLength(1));
    expect(result.current.phase).toBe('running');

    act(() => MockSocket.latest().emit({ type: 'summary', ...SUMMARY }));
    await waitFor(() =>
      expect(result.current.phase).toBe('awaiting-confirmation')
    );
  });

  it('ignores malformed frames without killing the run', async () => {
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());

    act(() => {
      MockSocket.latest().emit('not json at all');
      MockSocket.latest().emit('{"truncated":');
      MockSocket.latest().emit({
        type: 'log',
        level: 'info',
        message: 'alive',
      });
    });

    await waitFor(() => expect(result.current.log).toHaveLength(1));
    expect(result.current.phase).toBe('running');
  });

  it('tolerates a summary missing newer fields', async () => {
    // An older backend, or a field we add later. The accept path only needs
    // run_id; everything else is presentational.
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());
    act(() =>
      MockSocket.latest().emit({ type: 'summary', run_id: 'run-9', agents: [] })
    );

    await waitFor(() =>
      expect(result.current.phase).toBe('awaiting-confirmation')
    );
    await act(() => result.current.accept());
    expect(applyMock).toHaveBeenCalledWith('run-9');
  });

  it('starting again replaces the previous run and its socket', async () => {
    const { result } = renderHook(() => useModelDiscoveryRun(), { wrapper });
    act(() => result.current.start());
    act(() =>
      MockSocket.latest().emit({ type: 'log', level: 'info', message: 'first' })
    );
    await waitFor(() => expect(result.current.log).toHaveLength(1));
    const first = MockSocket.latest();

    act(() => result.current.start());

    expect(first.closed).toBe(true);
    expect(result.current.log).toHaveLength(0);
    expect(MockSocket.instances).toHaveLength(2);
  });

  it('closes the socket when the component unmounts', () => {
    // Otherwise a probe keeps streaming into a dead component.
    const { result, unmount } = renderHook(() => useModelDiscoveryRun(), {
      wrapper,
    });
    act(() => result.current.start());
    const socket = MockSocket.latest();

    unmount();

    expect(socket.closed).toBe(true);
  });
});
