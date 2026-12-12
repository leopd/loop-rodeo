import { useEffect, useState } from 'react';
import { serverNow, subscribeServerClock } from '@/lib/serverClock';

/**
 * The current time on the server's clock, re-read every `intervalMs` while
 * `enabled`. Use this, not `useNow`, to measure against a server timestamp.
 */
export function useServerNow(intervalMs = 1000, enabled = true): Date {
  const [now, setNow] = useState(serverNow);

  useEffect(() => {
    if (!enabled) return;
    const tick = () => setNow(serverNow());
    tick();
    const id = setInterval(tick, intervalMs);
    const unsubscribe = subscribeServerClock(tick);
    return () => {
      clearInterval(id);
      unsubscribe();
    };
  }, [intervalMs, enabled]);

  return now;
}
