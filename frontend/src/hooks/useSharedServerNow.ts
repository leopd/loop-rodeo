import { useSyncExternalStore } from 'react';
import { serverNow, subscribeServerClock } from '@/lib/serverClock';

/**
 * How often the shared clock ticks. Relative times only show whole minutes,
 * so this is fine enough to keep "just now" from lingering much past a minute.
 */
export const SHARED_NOW_INTERVAL_MS = 30_000;

let now = serverNow();
let timer: ReturnType<typeof setInterval> | null = null;
let unsubscribeClock: (() => void) | null = null;
const listeners = new Set<() => void>();

const tick = () => {
  now = serverNow();
  listeners.forEach((l) => l());
};

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (timer === null) {
    // The clock stops while nothing is listening, so the first subscriber
    // may be looking at a stale time.
    now = serverNow();
    timer = setInterval(tick, SHARED_NOW_INTERVAL_MS);
    // A newly measured server offset moves every label at once.
    unsubscribeClock = subscribeServerClock(tick);
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0 && timer !== null) {
      clearInterval(timer);
      timer = null;
      unsubscribeClock?.();
      unsubscribeClock = null;
    }
  };
}

const getSnapshot = () => now;

/**
 * The current time on the server's clock, from one timer shared by every
 * caller, so a board full of "5m ago" labels re-renders together.
 */
export function useSharedServerNow(): Date {
  return useSyncExternalStore(subscribe, getSnapshot);
}
