import { describe, it, expect } from 'vitest';
import { BaseCodingAgent } from 'shared/types';
import type { AgentDiscoveryDiff, DiscoverySummary } from 'shared/types';
import {
  applyDiscoveryEvent,
  endRunOnDisconnect,
  hasFailures,
  initialDiscoveryRunState,
  notableAgents,
  startRun,
  summarize,
} from './modelDiscovery';

function diff(overrides: Partial<AgentDiscoveryDiff> = {}): AgentDiscoveryDiff {
  return {
    executor: BaseCodingAgent.CLAUDE_CODE,
    added: [],
    removed: [],
    unchanged: 0,
    probed: true,
    error: null,
    ...overrides,
  } as AgentDiscoveryDiff;
}

function summary(overrides: Partial<DiscoverySummary> = {}): DiscoverySummary {
  return {
    run_id: 'run-1',
    agents: [],
    total_added: 0,
    total_removed: 0,
    total_unchanged: 0,
    is_noop: true,
    backup_path: null,
    ...overrides,
  } as DiscoverySummary;
}

describe('applyDiscoveryEvent', () => {
  it('appends log lines with stable increasing ids', () => {
    let state = startRun();
    state = applyDiscoveryEvent(state, {
      type: 'log',
      level: 'info',
      message: 'first',
    });
    state = applyDiscoveryEvent(state, {
      type: 'log',
      level: 'warn',
      message: 'second',
    });

    expect(state.log.map((l) => l.id)).toEqual([0, 1]);
    expect(state.log.map((l) => l.message)).toEqual(['first', 'second']);
    expect(state.log[1].level).toBe('warn');
    expect(state.phase).toBe('running');
  });

  it('moves to awaiting-confirmation on a summary, keeping the log', () => {
    let state = applyDiscoveryEvent(startRun(), {
      type: 'log',
      level: 'info',
      message: 'probing',
    });
    state = applyDiscoveryEvent(state, {
      type: 'summary',
      ...summary({ total_added: 2, is_noop: false }),
    });

    expect(state.phase).toBe('awaiting-confirmation');
    expect(state.summary?.total_added).toBe(2);
    // The log is what justifies the decision; it must survive the summary.
    expect(state.log).toHaveLength(1);
  });

  it('moves to failed on a failure event', () => {
    const state = applyDiscoveryEvent(startRun(), {
      type: 'failed',
      message: 'boom',
    });
    expect(state.phase).toBe('failed');
    expect(state.error).toBe('boom');
    expect(state.summary).toBeNull();
  });

  it('starting a run clears the previous run entirely', () => {
    const finished = applyDiscoveryEvent(startRun(), {
      type: 'summary',
      ...summary(),
    });
    const next = startRun();
    expect(next.summary).toBeNull();
    expect(next.log).toEqual([]);
    expect(finished.summary).not.toBeNull();
  });
});

describe('endRunOnDisconnect', () => {
  it('fails a run that was still in flight', () => {
    const state = endRunOnDisconnect(startRun());
    expect(state.phase).toBe('failed');
    expect(state.error).toMatch(/connection closed/i);
  });

  it('leaves a finished run alone', () => {
    // The socket closing right after the summary is the normal, healthy path —
    // it must not clobber a result the user is being asked about.
    const finished = applyDiscoveryEvent(startRun(), {
      type: 'summary',
      ...summary(),
    });
    expect(endRunOnDisconnect(finished)).toBe(finished);
  });

  it('leaves an idle run alone', () => {
    expect(endRunOnDisconnect(initialDiscoveryRunState)).toBe(
      initialDiscoveryRunState
    );
  });
});

describe('summarize', () => {
  it('says so when nothing changed', () => {
    expect(summarize(summary())).toMatch(/already up to date/i);
  });

  it('reports only the non-zero halves', () => {
    expect(summarize(summary({ total_added: 3, is_noop: false }))).toBe(
      '3 added'
    );
    expect(summarize(summary({ total_removed: 2, is_noop: false }))).toBe(
      '2 removed'
    );
    expect(
      summarize(summary({ total_added: 3, total_removed: 2, is_noop: false }))
    ).toBe('3 added, 2 removed');
  });
});

describe('notableAgents', () => {
  it('hides agents with nothing to report', () => {
    const result = notableAgents(
      summary({
        agents: [
          diff({ executor: BaseCodingAgent.CLAUDE_CODE, unchanged: 26 }),
          diff({ executor: BaseCodingAgent.CODEX, added: ['GPT-5 High'] }),
        ],
      })
    );
    expect(result.map((a) => a.executor)).toEqual([BaseCodingAgent.CODEX]);
  });

  it('shows failed agents even though they changed nothing', () => {
    const result = notableAgents(
      summary({
        agents: [
          diff({
            executor: BaseCodingAgent.CURSOR_AGENT,
            error: 'not logged in',
          }),
        ],
      })
    );
    expect(result).toHaveLength(1);
    expect(hasFailures(summary({ agents: result }))).toBe(true);
  });

  it('reports no failures when every agent succeeded', () => {
    expect(
      hasFailures(summary({ agents: [diff({ added: ['Opus High'] })] }))
    ).toBe(false);
  });
});
