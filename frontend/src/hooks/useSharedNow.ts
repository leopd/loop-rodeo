import { useSyncExternalStore } from 'react';

/**
 * How often the shared clock ticks. Relative times only show whole minutes,
 * so this is fine enough to keep "just now" from lingering much past a minute.
 */
export const SHARED_NOW_INTERVAL_MS = 30_000;

let now = new Date();
let timer: ReturnType<typeof setInterval> | null = null;
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (timer === null) {
    // The clock stops while nothing is listening, so the first subscriber
    // may be looking at a stale time.
    now = new Date();
    timer = setInterval(() => {
      now = new Date();
      listeners.forEach((l) => l());
    }, SHARED_NOW_INTERVAL_MS);
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0 && timer !== null) {
      clearInterval(timer);
      timer = null;
    }
  };
}

const getSnapshot = () => now;

/**
 * The current time, from one clock shared by every caller. Unlike `useNow`,
 * which gives each component its own timer, a board full of "5m ago" labels
 * re-renders together on a single interval.
 */
export function useSharedNow(): Date {
  return useSyncExternalStore(subscribe, getSnapshot);
}
