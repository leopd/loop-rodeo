import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import {
  BaseCodingAgent,
  ExecutionProcessStatus,
  type ExecutionProcess,
  type PatchType,
  type Workspace,
} from 'shared/types';
import type { StreamEntriesResult } from '@/utils/streamEntriesUntilIdle';
import type { StreamOptions } from '@/utils/streamJsonPatchEntries';

// The process list as the context currently reports it. Replace the array (and
// re-render) to change it: the hook keys its effects off the array's identity,
// as it does off the context's in the app.
const processes = { current: [] as ExecutionProcess[] };

vi.mock('@/contexts/ExecutionProcessesContext', () => ({
  useExecutionProcessesContext: () => ({
    executionProcessesVisible: processes.current,
  }),
}));

// Historic log streams. Each call parks until the test decides how that stream
// behaves, which is how a never-terminating log stream is simulated.
const streams: {
  url: string;
  onEntries?: (entries: PatchType[]) => void;
  signal?: AbortSignal;
  settle: (result: StreamEntriesResult<PatchType>) => void;
}[] = [];

vi.mock('@/utils/streamEntriesUntilIdle', () => ({
  streamEntriesUntilIdle: (opts: {
    url: string;
    onEntries?: (entries: PatchType[]) => void;
    signal?: AbortSignal;
  }) =>
    new Promise((resolve) => {
      streams.push({
        url: opts.url,
        onEntries: opts.onEntries,
        signal: opts.signal,
        settle: resolve,
      });
    }),
}));

// Live log streams of running processes: the test plays the server.
const liveStreams: {
  url: string;
  opts: StreamOptions<PatchType>;
  closed: boolean;
}[] = [];

vi.mock('@/utils/streamJsonPatchEntries', () => ({
  streamJsonPatchEntries: (url: string, opts: StreamOptions<PatchType>) => {
    const stream = { url, opts, closed: false };
    liveStreams.push(stream);
    return {
      getEntries: () => [],
      getSnapshot: () => ({ entries: [] }),
      isConnected: () => !stream.closed,
      onChange: () => () => {},
      close: () => {
        stream.closed = true;
      },
    };
  },
}));

// Retries are spaced half a second apart in the app; nothing here is about
// the spacing.
vi.mock('./constants', async (importOriginal) => ({
  ...(await importOriginal<typeof import('./constants')>()),
  runningStreamRetryDelayMs: () => 1,
}));

const { useConversationHistoryOld } = await import(
  './useConversationHistoryOld'
);

const makeProcess = (
  id: string,
  overrides: Partial<ExecutionProcess> = {}
): ExecutionProcess => ({
  id,
  session_id: 'session-1',
  run_reason: 'codingagent',
  executor_action: {
    typ: {
      type: 'CodingAgentInitialRequest',
      prompt: `prompt for ${id}`,
      executor_profile_id: {
        executor: BaseCodingAgent.CLAUDE_CODE,
        variant: null,
      },
      working_dir: null,
    },
    next_action: null,
  },
  status: ExecutionProcessStatus.killed,
  exit_code: null,
  dropped: false,
  started_at: '2026-01-01T00:00:00Z',
  completed_at: '2026-01-01T00:01:00Z',
  created_at: '2026-01-01T00:00:00Z',
  updated_at: '2026-01-01T00:01:00Z',
  ...overrides,
});

const running = (id: string, overrides: Partial<ExecutionProcess> = {}) =>
  makeProcess(id, {
    status: ExecutionProcessStatus.running,
    completed_at: null,
    ...overrides,
  });

/** Finished processes created a minute apart, oldest first. */
const finishedInOrder = (...ids: string[]) =>
  ids.map((id, i) =>
    makeProcess(id, { created_at: `2026-01-01T00:0${i}:00Z` })
  );

const attempt = { id: 'workspace-1' } as Workspace;

const assistantEntry = (content: string): PatchType => ({
  type: 'NORMALIZED_ENTRY',
  content: {
    entry_type: { type: 'assistant_message' },
    content,
    timestamp: null,
  },
});

const lines = (prefix: string, count: number) =>
  Array.from({ length: count }, (_, i) => assistantEntry(`${prefix} ${i}`));

type Emit = ReturnType<typeof vi.fn>;
const lastEntries = (onEntriesUpdated: Emit) =>
  JSON.stringify(onEntriesUpdated.mock.calls.at(-1)?.[0]);

const renderHistory = () => {
  const onEntriesUpdated = vi.fn();
  const hook = renderHook(() =>
    useConversationHistoryOld({ attempt, onEntriesUpdated })
  );
  return { onEntriesUpdated, ...hook };
};

/** Let whatever is waiting on a timer or a promise get on with it. */
const settle = (ms = 20) =>
  act(() => new Promise<void>((resolve) => setTimeout(resolve, ms)));

afterEach(() => {
  cleanup();
  streams.length = 0;
  liveStreams.length = 0;
  processes.current = [];
  vi.clearAllMocks();
});

describe('useConversationHistoryOld', () => {
  it('clears the loading flag from a stream that has not finished yet', async () => {
    processes.current = [makeProcess('older'), makeProcess('newest')];
    const { onEntriesUpdated } = renderHistory();

    // The reset emit puts the loading overlay up.
    expect(onEntriesUpdated.mock.calls[0][2]).toBe(true);

    // History is loaded newest-first, so that's the stream that gates the view.
    await waitFor(() => expect(streams).toHaveLength(1));
    expect(streams[0].url).toContain('newest');

    // Entries arrive, but the stream stays open — as it does for an execution
    // whose MsgStore was left behind by a kill that didn't land.
    streams[0].onEntries?.([assistantEntry('partial answer')]);

    await waitFor(() => {
      const emitted = onEntriesUpdated.mock.calls.filter(
        ([, , loading]) => loading === false
      );
      expect(emitted.length).toBeGreaterThan(0);
      expect(JSON.stringify(emitted.at(-1)?.[0])).toContain('partial answer');
    });
  });

  it('still loads older processes behind one that never finishes', async () => {
    processes.current = [makeProcess('older'), makeProcess('newest')];
    const { onEntriesUpdated } = renderHistory();

    await waitFor(() => expect(streams).toHaveLength(1));

    // What `streamEntriesUntilIdle` does when it gives up on a silent socket:
    // hand back what arrived, flagged as stalled.
    streams[0].settle({
      entries: [assistantEntry('newest, truncated')],
      reason: 'stalled',
    });

    // The loop moves on to the older process instead of being stuck.
    await waitFor(() => expect(streams).toHaveLength(2));
    expect(streams[1].url).toContain('older');

    streams[1].settle({
      entries: [assistantEntry('older, complete')],
      reason: 'finished',
    });

    await waitFor(() => {
      const last = lastEntries(onEntriesUpdated);
      expect(last).toContain('older, complete');
      expect(last).toContain('newest, truncated');
    });
  });
});

describe('loading a long history', () => {
  // Three finished turns. The newest has enough entries to count as the
  // initial payload on its own, so the other two are loaded as backfill.
  const openThreeTurns = async () => {
    processes.current = finishedInOrder('p1', 'p2', 'p3');
    const hook = renderHistory();
    await waitFor(() => expect(streams).toHaveLength(1));
    expect(streams[0].url).toContain('p3');
    streams[0].settle({ entries: lines('p3 line', 11), reason: 'finished' });
    await waitFor(() => expect(streams).toHaveLength(2));
    expect(streams[1].url).toContain('p2');
    return hook;
  };

  it('loads the rest of the history in the background', async () => {
    const { onEntriesUpdated } = await openThreeTurns();

    streams[1].settle({ entries: lines('p2 line', 3), reason: 'finished' });
    await waitFor(() => expect(streams).toHaveLength(3));
    streams[2].settle({ entries: lines('p1 line', 3), reason: 'finished' });

    await waitFor(() => {
      expect(onEntriesUpdated.mock.calls.at(-1)?.[1]).toBe('historic');
      expect(lastEntries(onEntriesUpdated)).toContain('p1 line 2');
    });
  });

  it('carries on when the process list changes mid-load', async () => {
    // A follow-up sent, or a cleanup script starting, while a long history is
    // still coming in. The load used to be cancelled by that and never
    // resumed, leaving the top of the conversation missing until a reload.
    const { onEntriesUpdated, rerender } = await openThreeTurns();

    processes.current = [
      ...processes.current,
      running('p4', { created_at: '2026-01-01T00:09:00Z' }),
    ];
    rerender();

    streams[1].settle({ entries: lines('p2 line', 3), reason: 'finished' });
    await waitFor(() => expect(streams).toHaveLength(3));
    expect(streams[2].url).toContain('p1');
    streams[2].settle({ entries: lines('p1 line', 3), reason: 'finished' });

    await waitFor(() => {
      const last = lastEntries(onEntriesUpdated);
      expect(last).toContain('p1 line 2');
      expect(last).toContain('p2 line 2');
      expect(last).toContain('prompt for p4');
    });
  });

  it('does not load the same process twice when the list changes', async () => {
    const { rerender } = await openThreeTurns();

    processes.current = [
      ...processes.current,
      running('p4', { created_at: '2026-01-01T00:09:00Z' }),
    ];
    rerender();
    await settle();

    // Still just the one request for p2 that was already in flight.
    expect(streams.filter((s) => s.url.includes('p2'))).toHaveLength(1);
  });

  it('shows a process in full as soon as its own stream is done', async () => {
    // Partial emits are throttled, so what they leave on display can stop
    // short. The complete log must replace it without waiting for the other
    // processes in the same pass.
    processes.current = finishedInOrder('p1', 'p2');
    const { onEntriesUpdated } = renderHistory();
    await waitFor(() => expect(streams).toHaveLength(1));

    // p2 is short, so the initial pass goes on to p1 afterwards.
    streams[0].onEntries?.([assistantEntry('p2 first')]);
    streams[0].settle({
      entries: [assistantEntry('p2 first'), assistantEntry('p2 last')],
      reason: 'finished',
    });
    await waitFor(() => expect(streams).toHaveLength(2));

    // p1's first batch triggers an emit while p1 is still loading.
    streams[1].onEntries?.([assistantEntry('p1 first')]);

    await waitFor(() =>
      expect(lastEntries(onEntriesUpdated)).toContain('p1 first')
    );
    expect(lastEntries(onEntriesUpdated)).toContain('p2 last');
  });
});

describe('a running process', () => {
  it('is on display from the moment the conversation opens', () => {
    // The effect that resets the state used to run *after* the one that puts
    // the running process on display, wiping it out again.
    processes.current = [running('p1')];
    const { onEntriesUpdated } = renderHistory();

    expect(onEntriesUpdated.mock.calls[0][2]).toBe(true);
    expect(lastEntries(onEntriesUpdated)).toContain('prompt for p1');
    expect(onEntriesUpdated.mock.calls.at(-1)?.[2]).toBe(false);
  });

  it('streams its output as it is produced', async () => {
    processes.current = [running('p1')];
    const { onEntriesUpdated } = renderHistory();
    await waitFor(() => expect(liveStreams).toHaveLength(1));
    expect(liveStreams[0].url).toContain('p1');

    act(() => liveStreams[0].opts.onEntries?.([assistantEntry('working')]));

    expect(lastEntries(onEntriesUpdated)).toContain('working');
    expect(onEntriesUpdated.mock.calls.at(-1)?.[1]).toBe('running');
  });

  // The log stream and the process status come over different sockets. When
  // the log's end arrives first, the process still reads as running, and the
  // status that follows must still take the spinner down and bring up the
  // next-action card — the user was left with a "finished" task showing a
  // spinner, a Stop button and no Summary & Actions.
  it('shows the next action once it finishes, whichever socket says so first', async () => {
    processes.current = [running('p1')];
    const { onEntriesUpdated, rerender } = renderHistory();
    await waitFor(() => expect(liveStreams).toHaveLength(1));

    act(() => liveStreams[0].opts.onEntries?.([assistantEntry('all done')]));
    act(() => liveStreams[0].opts.onFinished?.([assistantEntry('all done')]));
    expect(lastEntries(onEntriesUpdated)).toContain('"type":"loading"');
    expect(lastEntries(onEntriesUpdated)).not.toContain('next_action');

    processes.current = [
      makeProcess('p1', { status: ExecutionProcessStatus.completed }),
    ];
    rerender();
    await settle();

    expect(lastEntries(onEntriesUpdated)).toContain('all done');
    expect(lastEntries(onEntriesUpdated)).toContain('next_action');
    expect(lastEntries(onEntriesUpdated)).not.toContain('"type":"loading"');
  });

  it('opens one stream per process, however often the list updates', async () => {
    processes.current = [running('p1')];
    const { rerender } = renderHistory();
    await waitFor(() => expect(liveStreams).toHaveLength(1));

    processes.current = [running('p1', { updated_at: '2026-01-01T00:05:00Z' })];
    rerender();
    await settle();

    expect(liveStreams).toHaveLength(1);
  });

  it('keeps trying for as long as it takes the stream to exist', async () => {
    // The process row exists before the agent has been spawned, and the log
    // stream only afterwards — up to 30 seconds later. Giving up (as the old
    // 20-try limit did, after 10 seconds) left the prompt on screen with no
    // response under it, for good.
    processes.current = [running('p1')];
    const { onEntriesUpdated } = renderHistory();

    for (let attemptNo = 0; attemptNo < 25; attemptNo++) {
      await waitFor(() => expect(liveStreams).toHaveLength(attemptNo + 1), {
        interval: 2,
      });
      act(() => liveStreams[attemptNo].opts.onError?.(new Error('not yet')));
    }
    await waitFor(() => expect(liveStreams).toHaveLength(26), { interval: 2 });

    act(() => liveStreams[25].opts.onEntries?.([assistantEntry('at last')]));

    expect(lastEntries(onEntriesUpdated)).toContain('at last');
  });

  it('reconnects when the stream drops mid-run', async () => {
    processes.current = [running('p1')];
    const { onEntriesUpdated } = renderHistory();
    await waitFor(() => expect(liveStreams).toHaveLength(1));
    act(() => liveStreams[0].opts.onEntries?.([assistantEntry('before')]));

    act(() => liveStreams[0].opts.onError?.(new Error('dropped')));

    await waitFor(() => expect(liveStreams).toHaveLength(2));
    expect(liveStreams[0].closed).toBe(true);
    act(() =>
      liveStreams[1].opts.onEntries?.([
        assistantEntry('before'),
        assistantEntry('after'),
      ])
    );
    expect(lastEntries(onEntriesUpdated)).toContain('after');
  });

  it('reads the stored log if the process ended while the stream was down', async () => {
    processes.current = [running('p1')];
    const { onEntriesUpdated, rerender } = renderHistory();
    await waitFor(() => expect(liveStreams).toHaveLength(1));

    // The agent finishes while we have no working stream to hear about it.
    processes.current = [
      makeProcess('p1', { status: ExecutionProcessStatus.completed }),
    ];
    rerender();
    act(() => liveStreams[0].opts.onError?.(new Error('dropped')));

    await waitFor(() => expect(streams).toHaveLength(1));
    expect(streams[0].url).toContain('p1');
    streams[0].settle({
      entries: [assistantEntry('the whole answer')],
      reason: 'finished',
    });

    await waitFor(() =>
      expect(lastEntries(onEntriesUpdated)).toContain('the whole answer')
    );
    // And it doesn't go back to asking for a live stream.
    expect(liveStreams).toHaveLength(1);
  });

  it('stops trying once the process has been removed', async () => {
    processes.current = [finishedInOrder('p0')[0], running('p1')];
    const { rerender } = renderHistory();
    await waitFor(() => expect(liveStreams).toHaveLength(1));

    processes.current = [processes.current[0]];
    rerender();
    act(() => liveStreams[0].opts.onError?.(new Error('gone')));
    await settle();

    expect(liveStreams).toHaveLength(1);
    expect(streams.some((s) => s.url.includes('p1'))).toBe(false);
  });
});

describe('when the conversation goes away', () => {
  // Everything the hook starts is asynchronous and outlives it. A running
  // agent's stream stays open until the agent is done; left alone it keeps
  // emitting into a callback that feeds shared state — which is how the
  // conversation you had clicked away from broke collapsing in the one you
  // were looking at.
  it('closes the live stream of a running process', async () => {
    processes.current = [running('p1')];
    const { unmount } = renderHistory();
    await waitFor(() => expect(liveStreams).toHaveLength(1));

    unmount();

    expect(liveStreams[0].closed).toBe(true);
  });

  it('emits nothing more, whatever the stream still delivers', async () => {
    processes.current = [running('p1')];
    const { onEntriesUpdated, unmount } = renderHistory();
    await waitFor(() => expect(liveStreams).toHaveLength(1));
    act(() => liveStreams[0].opts.onEntries?.([assistantEntry('working')]));
    unmount();
    const emitted = onEntriesUpdated.mock.calls.length;

    liveStreams[0].opts.onEntries?.([
      assistantEntry('working'),
      assistantEntry('still working'),
    ]);
    liveStreams[0].opts.onFinished?.([]);
    await settle(150);

    expect(onEntriesUpdated.mock.calls).toHaveLength(emitted);
  });

  it('does not reopen the stream it just closed', async () => {
    processes.current = [running('p1')];
    const { unmount } = renderHistory();
    await waitFor(() => expect(liveStreams).toHaveLength(1));

    unmount();
    liveStreams[0].opts.onError?.(new Error('closed'));
    await settle();

    expect(liveStreams).toHaveLength(1);
  });

  it('stops retrying a stream that never came up', async () => {
    processes.current = [running('p1')];
    const { unmount } = renderHistory();
    await waitFor(() => expect(liveStreams).toHaveLength(1));
    act(() => liveStreams[0].opts.onError?.(new Error('not yet')));
    await waitFor(() => expect(liveStreams).toHaveLength(2));

    unmount();
    liveStreams[1].opts.onError?.(new Error('not yet'));
    await settle();

    expect(liveStreams).toHaveLength(2);
  });

  it('abandons the history it was still downloading', async () => {
    processes.current = [makeProcess('older'), makeProcess('newest')];
    const { onEntriesUpdated, unmount } = renderHistory();
    await waitFor(() => expect(streams).toHaveLength(1));
    const emitted = onEntriesUpdated.mock.calls.length;

    unmount();

    expect(streams[0].signal?.aborted).toBe(true);
    streams[0].onEntries?.([assistantEntry('late')]);
    streams[0].settle({ entries: [assistantEntry('late')], reason: 'aborted' });
    await settle(150);

    // Nothing emitted, and the next process in line is never asked for.
    expect(onEntriesUpdated.mock.calls).toHaveLength(emitted);
    expect(streams).toHaveLength(1);
  });
});
