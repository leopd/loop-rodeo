import type { PatchTypeWithKey } from './types';

export const MIN_INITIAL_ENTRIES = 10;
export const REMAINING_BATCH_SIZE = 50;

/**
 * How long a historic log stream may go completely silent before we stop
 * waiting for it and keep going with whatever arrived.
 *
 * Deliberately a silence (stall) budget rather than a total deadline: these
 * histories run to megabytes, which is minutes of honest transfer on a slow
 * mobile connection, and no total deadline can tell that apart from a stream
 * that will never terminate. What distinguishes the two is that a dead stream
 * sends nothing at all — the server replays history as a continuous burst of
 * patches, so even a bad link keeps the gaps between frames small.
 */
export const HISTORIC_LOG_STALL_TIMEOUT_MS = 30_000;

/**
 * Minimum gap between re-renders while a single historic stream is still
 * filling. The first batch always emits immediately (that's what takes the
 * loading overlay down); after that we'd otherwise re-flatten and re-filter
 * the whole conversation on every frame.
 */
export const PARTIAL_EMIT_THROTTLE_MS = 300;

/**
 * How long to wait before trying a running process's log stream again.
 *
 * Quick at first: the usual reason it isn't there is that the agent is still
 * starting, and the response should appear the moment it does. Slower once
 * that window has clearly passed, since from then on it is retried for as long
 * as the process runs.
 */
export const runningStreamRetryDelayMs = (attempt: number) =>
  attempt < 20 ? 500 : 3_000;

export const makeLoadingPatch = (
  executionProcessId: string
): PatchTypeWithKey => ({
  type: 'NORMALIZED_ENTRY',
  content: {
    entry_type: {
      type: 'loading',
    },
    content: '',
    timestamp: null,
  },
  patchKey: `${executionProcessId}:loading`,
  executionProcessId,
});

export const nextActionPatch: (
  failed: boolean,
  execution_processes: number,
  needs_setup: boolean,
  setup_help_text?: string
) => PatchTypeWithKey = (
  failed,
  execution_processes,
  needs_setup,
  setup_help_text
) => ({
  type: 'NORMALIZED_ENTRY',
  content: {
    entry_type: {
      type: 'next_action',
      failed: failed,
      execution_processes: execution_processes,
      needs_setup: needs_setup,
      setup_help_text: setup_help_text ?? null,
    },
    content: '',
    timestamp: null,
  },
  patchKey: 'next_action',
  executionProcessId: '',
});
