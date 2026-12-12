import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
  MAX_ROUND_TRIP_MS,
  estimateOffset,
  fromServerTime,
  getServerClockOffset,
  resetServerClockForTests,
  serverNow,
  subscribeServerClock,
  syncServerClock,
  toServerTime,
} from './serverClock';

const BROWSER_NOW = new Date('2026-06-01T12:00:00Z').getTime();
const SEVEN_HOURS = 7 * 60 * 60_000;

beforeEach(() => {
  vi.useFakeTimers({ now: BROWSER_NOW });
  resetServerClockForTests();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  resetServerClockForTests();
});

/** A server whose clock is `offset` ahead and answers after `delay` ms. */
const server =
  (offset: number, delay = 100) =>
  () =>
    new Promise<number>((resolve) => {
      // The server reads its clock halfway through the round trip.
      setTimeout(() => {
        const at = Date.now() + offset;
        setTimeout(() => resolve(at), delay / 2);
      }, delay / 2);
    });

const sync = async (fetchServerMs: () => Promise<number>) => {
  const done = syncServerClock(fetchServerMs);
  await vi.runAllTimersAsync();
  await done;
};

describe('estimateOffset', () => {
  it('assumes the server read its clock halfway through the round trip', () => {
    expect(estimateOffset(1_000, 5_050, 1_100)).toBe(4_000);
  });

  it('distrusts a slow round trip', () => {
    expect(estimateOffset(0, 0, MAX_ROUND_TRIP_MS + 1)).toBeNull();
  });

  it('distrusts a browser clock that went backwards mid-request', () => {
    expect(estimateOffset(1_000, 0, 900)).toBeNull();
  });
});

describe('syncServerClock', () => {
  it('starts out trusting the browser clock', () => {
    expect(serverNow().getTime()).toBe(BROWSER_NOW);
  });

  it('puts "now" on the server clock when the server runs fast', async () => {
    await sync(server(SEVEN_HOURS));

    expect(getServerClockOffset()).toBe(SEVEN_HOURS);
    expect(serverNow().getTime()).toBe(Date.now() + SEVEN_HOURS);
  });

  it('and when it runs slow', async () => {
    await sync(server(-SEVEN_HOURS));

    expect(getServerClockOffset()).toBe(-SEVEN_HOURS);
  });

  it('follows the server clock when it is put right', async () => {
    await sync(server(SEVEN_HOURS));
    await sync(server(0));

    expect(getServerClockOffset()).toBe(0);
  });

  it('ignores jitter of under a second', async () => {
    await sync(server(SEVEN_HOURS));
    const listener = vi.fn();
    subscribeServerClock(listener);

    await sync(server(SEVEN_HOURS + 400));

    expect(getServerClockOffset()).toBe(SEVEN_HOURS);
    expect(listener).not.toHaveBeenCalled();
  });

  it('tells subscribers when the offset changes', async () => {
    const listener = vi.fn();
    const unsubscribe = subscribeServerClock(listener);

    await sync(server(SEVEN_HOURS));
    expect(listener).toHaveBeenCalledTimes(1);

    unsubscribe();
    await sync(server(0));
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it('ignores a measurement that took too long', async () => {
    await sync(server(SEVEN_HOURS, MAX_ROUND_TRIP_MS + 100));

    expect(getServerClockOffset()).toBe(0);
  });

  it('keeps the last offset when the server cannot be reached', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    await sync(server(SEVEN_HOURS));

    await sync(() => Promise.reject(new Error('offline')));

    expect(getServerClockOffset()).toBe(SEVEN_HOURS);
  });
});

describe('converting between clocks', () => {
  it('round-trips a time the user picked through the server clock', async () => {
    await sync(server(SEVEN_HOURS));
    const picked = new Date('2026-06-01T15:00:00Z');

    const onServer = toServerTime(picked);

    expect(onServer.getTime()).toBe(picked.getTime() + SEVEN_HOURS);
    expect(fromServerTime(onServer).getTime()).toBe(picked.getTime());
  });
});
