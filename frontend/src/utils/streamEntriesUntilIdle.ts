// streamEntriesUntilIdle.ts - read a JSON-patch log stream to its end, or to
// the point where it stops saying anything at all.
import { streamJsonPatchEntries } from '@/utils/streamJsonPatchEntries';

export type StreamEndReason = 'finished' | 'error' | 'stalled' | 'aborted';

export interface StreamEntriesResult<E> {
  /** Everything that arrived before the stream ended, however it ended. */
  entries: E[];
  reason: StreamEndReason;
}

export interface StreamEntriesUntilIdleOptions<E> {
  url: string;
  /** Milliseconds of silence after which we give up on the stream. */
  stallTimeoutMs: number;
  /** Called as entries arrive, so callers can render before the stream ends. */
  onEntries?: (entries: E[]) => void;
  /** Stops reading and closes the socket when the caller no longer cares. */
  signal?: AbortSignal;
  /** Seam for tests; defaults to the real WebSocket-backed stream. */
  stream?: typeof streamJsonPatchEntries;
}

/**
 * Read a log stream until it reports `finished`, errors, goes quiet for
 * `stallTimeoutMs`, or is aborted.
 *
 * The plain `streamJsonPatchEntries` promise wrapper has no way out other than
 * `finished`: a socket that stays open and silent — which is what a server
 * serving a leaked `MsgStore` for an already-dead execution produces — blocks
 * the caller forever. The stall timer is reset by every batch of entries, so
 * a slow but live transfer is never cut off; only genuine silence is.
 *
 * Always resolves, never rejects: a stream that stalled or errored still
 * returns the entries it managed to deliver.
 */
export function streamEntriesUntilIdle<E>({
  url,
  stallTimeoutMs,
  onEntries,
  signal,
  stream = streamJsonPatchEntries,
}: StreamEntriesUntilIdleOptions<E>): Promise<StreamEntriesResult<E>> {
  return new Promise((resolve) => {
    if (signal?.aborted) {
      resolve({ entries: [], reason: 'aborted' });
      return;
    }

    let settled = false;
    let stallTimer: ReturnType<typeof setTimeout> | undefined;
    // Tracked here rather than read back off the controller, so that the
    // callbacks below never have to reach a binding that isn't assigned yet.
    let latestEntries: E[] = [];

    const settle = (reason: StreamEndReason, entries: E[]) => {
      if (settled) return;
      settled = true;
      if (stallTimer !== undefined) clearTimeout(stallTimer);
      signal?.removeEventListener('abort', onAbort);
      controller.close();
      resolve({ entries, reason });
    };

    const onAbort = () => settle('aborted', latestEntries);

    const armStallTimer = () => {
      if (stallTimer !== undefined) clearTimeout(stallTimer);
      stallTimer = setTimeout(
        () => settle('stalled', latestEntries),
        stallTimeoutMs
      );
    };

    // Safe to reference `controller` from the callbacks: none of them can run
    // before the socket has been handed back.
    const controller = stream<E>(url, {
      onEntries: (entries) => {
        latestEntries = entries;
        armStallTimer();
        onEntries?.(entries);
      },
      onFinished: (entries) => settle('finished', entries),
      onError: () => settle('error', latestEntries),
    });

    signal?.addEventListener('abort', onAbort);

    // Also covers a socket that never connects or never says anything.
    armStallTimer();
  });
}
