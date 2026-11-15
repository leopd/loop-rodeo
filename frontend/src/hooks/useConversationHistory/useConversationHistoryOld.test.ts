import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook, waitFor } from '@testing-library/react';
import {
  BaseCodingAgent,
  ExecutionProcessStatus,
  type ExecutionProcess,
  type PatchType,
  type Workspace,
} from 'shared/types';
import type { StreamEntriesResult } from '@/utils/streamEntriesUntilIdle';

const executionProcessesVisible: ExecutionProcess[] = [];

vi.mock('@/contexts/ExecutionProcessesContext', () => ({
  useExecutionProcessesContext: () => ({ executionProcessesVisible }),
}));

// Each call parks until the test decides how that stream behaves, which is how
// a never-terminating log stream is simulated.
const streams: {
  url: string;
  onEntries?: (entries: PatchType[]) => void;
  settle: (result: StreamEntriesResult<PatchType>) => void;
}[] = [];

vi.mock('@/utils/streamEntriesUntilIdle', () => ({
  streamEntriesUntilIdle: (opts: {
    url: string;
    onEntries?: (entries: PatchType[]) => void;
  }) =>
    new Promise((resolve) => {
      streams.push({ url: opts.url, onEntries: opts.onEntries, settle: resolve });
    }),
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

const attempt = { id: 'workspace-1' } as Workspace;

const assistantEntry = (content: string): PatchType => ({
  type: 'NORMALIZED_ENTRY',
  content: {
    entry_type: { type: 'assistant_message' },
    content,
    timestamp: null,
  },
});

afterEach(() => {
  cleanup();
  streams.length = 0;
  executionProcessesVisible.length = 0;
  vi.clearAllMocks();
});

describe('useConversationHistoryOld', () => {
  it('clears the loading flag from a stream that has not finished yet', async () => {
    executionProcessesVisible.push(makeProcess('older'), makeProcess('newest'));
    const onEntriesUpdated = vi.fn();

    renderHook(() => useConversationHistoryOld({ attempt, onEntriesUpdated }));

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
    executionProcessesVisible.push(makeProcess('older'), makeProcess('newest'));
    const onEntriesUpdated = vi.fn();

    renderHook(() => useConversationHistoryOld({ attempt, onEntriesUpdated }));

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
      const last = JSON.stringify(onEntriesUpdated.mock.calls.at(-1)?.[0]);
      expect(last).toContain('older, complete');
      expect(last).toContain('newest, truncated');
    });
  });
});
