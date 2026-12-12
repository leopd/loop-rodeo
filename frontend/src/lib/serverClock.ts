/**
 * The server's clock, as seen from the browser.
 *
 * Every timestamp the server hands out (when a run started, when a follow-up
 * is due, when an approval times out) is on the server's clock, and the two
 * clocks can disagree by hours: a machine whose clock jumps forward on resume
 * and is then slewed back over days by NTP is enough. Comparing those
 * timestamps against the browser's `Date.now()` then makes everything recent
 * read "just now", and makes countdowns wrong by the same amount.
 *
 * So anything that measures a server timestamp against "now" uses
 * `serverNow()`, the browser's clock corrected by the measured offset, and
 * anything that turns a time the user picked into a server timestamp goes
 * through `toServerTime()`.
 */
import { serverTimeApi } from '@/lib/api';

/** Samples slower than this say too little about the offset to be worth using. */
export const MAX_ROUND_TRIP_MS = 5_000;
/** Offset changes smaller than this are network jitter, not a clock change. */
export const MIN_OFFSET_CHANGE_MS = 1_000;
/** How often to re-measure, so a clock that jumps is noticed. */
export const RESYNC_INTERVAL_MS = 5 * 60_000;

/** server time = browser time + offset */
let offsetMs = 0;
const listeners = new Set<() => void>();

/**
 * The offset implied by one request, assuming the server read its clock
 * halfway through the round trip; or null if the round trip took too long to
 * trust (or the browser's clock moved backwards during it).
 */
export function estimateOffset(
  sentAt: number,
  serverMs: number,
  receivedAt: number
): number | null {
  const roundTrip = receivedAt - sentAt;
  if (roundTrip < 0 || roundTrip > MAX_ROUND_TRIP_MS) return null;
  return Math.round(serverMs - (sentAt + roundTrip / 2));
}

export function getServerClockOffset(): number {
  return offsetMs;
}

/** The current time on the server's clock. */
export function serverNow(): Date {
  return new Date(Date.now() + offsetMs);
}

/** A time on the browser's clock, as the server's clock would show it. */
export function toServerTime(browserTime: Date): Date {
  return new Date(browserTime.getTime() + offsetMs);
}

/** A time on the server's clock, as the browser's clock would show it. */
export function fromServerTime(serverTime: Date): Date {
  return new Date(serverTime.getTime() - offsetMs);
}

/** Called whenever the offset changes. Returns an unsubscribe function. */
export function subscribeServerClock(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function setOffset(next: number) {
  if (Math.abs(next - offsetMs) < MIN_OFFSET_CHANGE_MS) return;
  offsetMs = next;
  listeners.forEach((l) => l());
}

/** Measure the offset once. Failures keep the last known offset. */
export async function syncServerClock(
  fetchServerMs: () => Promise<number> = async () =>
    (await serverTimeApi.get()).now_ms
): Promise<void> {
  try {
    const sentAt = Date.now();
    const serverMs = await fetchServerMs();
    const estimate = estimateOffset(sentAt, serverMs, Date.now());
    if (estimate !== null) setOffset(estimate);
  } catch (err) {
    console.warn('Could not read the server clock:', err);
  }
}

let started = false;

/**
 * Measure now, then keep measuring: periodically, and whenever the page comes
 * back from the background, since a sleeping machine is when clocks jump.
 */
export function startServerClockSync(): void {
  if (started) return;
  started = true;
  const sync = () => void syncServerClock();
  sync();
  setInterval(sync, RESYNC_INTERVAL_MS);
  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible') sync();
  });
  window.addEventListener('online', sync);
}

/** For tests: forget everything measured so far. */
export function resetServerClockForTests(offset = 0): void {
  offsetMs = offset;
  listeners.forEach((l) => l());
}
