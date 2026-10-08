import type {
  AgentDiscoveryDiff,
  DiscoveryEvent,
  DiscoveryLogLevel,
  DiscoverySummary,
} from 'shared/types';

/** A line in the run log, as rendered. */
export interface DiscoveryLogLine {
  /** Stable key for React; the stream has no ids of its own. */
  id: number;
  level: DiscoveryLogLevel;
  message: string;
}

export type DiscoveryRunPhase =
  | 'idle'
  | 'running'
  | 'awaiting-confirmation'
  | 'failed';

export interface DiscoveryRunState {
  phase: DiscoveryRunPhase;
  log: DiscoveryLogLine[];
  summary: DiscoverySummary | null;
  error: string | null;
}

export const initialDiscoveryRunState: DiscoveryRunState = {
  phase: 'idle',
  log: [],
  summary: null,
  error: null,
};

/** Reset to a fresh run, keeping nothing from the previous one. */
export function startRun(): DiscoveryRunState {
  return { phase: 'running', log: [], summary: null, error: null };
}

/**
 * Fold one streamed event into the run state.
 *
 * Kept pure and separate from the socket so the state machine can be tested
 * directly — the interesting cases (a summary arriving after a warning, a
 * failure mid-run) are awkward to drive through a real WebSocket.
 */
export function applyDiscoveryEvent(
  state: DiscoveryRunState,
  event: DiscoveryEvent
): DiscoveryRunState {
  switch (event.type) {
    case 'log':
      return {
        ...state,
        log: [
          ...state.log,
          { id: state.log.length, level: event.level, message: event.message },
        ],
      };
    case 'summary':
      return {
        ...state,
        phase: 'awaiting-confirmation',
        summary: event,
      };
    case 'failed':
      return {
        ...state,
        phase: 'failed',
        error: event.message,
      };
    default:
      return state;
  }
}

/**
 * A socket that closes before sending a terminal event leaves the run with no
 * result. Surface that rather than spinning forever.
 */
export function endRunOnDisconnect(
  state: DiscoveryRunState
): DiscoveryRunState {
  if (state.phase !== 'running') return state;
  return {
    ...state,
    phase: 'failed',
    error: 'The connection closed before discovery finished.',
  };
}

/** One-line description of what applying the run would do. */
export function summarize(summary: DiscoverySummary): string {
  if (summary.is_noop) {
    return 'No changes — your model list is already up to date.';
  }
  const parts: string[] = [];
  if (summary.total_added > 0) {
    parts.push(`${summary.total_added} added`);
  }
  if (summary.total_removed > 0) {
    parts.push(`${summary.total_removed} removed`);
  }
  return parts.join(', ');
}

/** Agents worth showing in the summary: changed, or failed and worth flagging. */
export function notableAgents(
  summary: DiscoverySummary
): AgentDiscoveryDiff[] {
  return summary.agents.filter(
    (agent) =>
      agent.added.length > 0 || agent.removed.length > 0 || agent.error !== null
  );
}

/** True when any agent failed, so the UI can warn before the user commits. */
export function hasFailures(summary: DiscoverySummary): boolean {
  return summary.agents.some((agent) => agent.error !== null);
}
