import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { resetServerClockForTests } from '@/lib/serverClock';
import {
  SHARED_NOW_INTERVAL_MS,
  useSharedServerNow,
} from './useSharedServerNow';

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-06-01T00:00:00Z'));
  resetServerClockForTests(0);
});
afterEach(() => {
  cleanup();
  resetServerClockForTests(0);
  vi.useRealTimers();
});

describe('useSharedServerNow', () => {
  it('runs one timer for every caller, and only while someone listens', () => {
    const a = renderHook(() => useSharedServerNow());
    const b = renderHook(() => useSharedServerNow());
    expect(vi.getTimerCount()).toBe(1);

    act(() => vi.advanceTimersByTime(SHARED_NOW_INTERVAL_MS));
    expect(a.result.current.toISOString()).toBe('2026-06-01T00:00:30.000Z');
    // Both see the very same Date: they re-render together.
    expect(b.result.current).toBe(a.result.current);

    a.unmount();
    expect(vi.getTimerCount()).toBe(1);
    b.unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it('a first subscriber after a quiet spell sees the current time', () => {
    const first = renderHook(() => useSharedServerNow());
    first.unmount();
    vi.setSystemTime(new Date('2026-06-01T05:00:00Z'));
    const { result } = renderHook(() => useSharedServerNow());
    expect(result.current.toISOString()).toBe('2026-06-01T05:00:00.000Z');
  });

  it('follows a change in the server clock offset', () => {
    const { result } = renderHook(() => useSharedServerNow());
    act(() => resetServerClockForTests(120_000));
    expect(result.current.toISOString()).toBe('2026-06-01T00:02:00.000Z');
  });
});
