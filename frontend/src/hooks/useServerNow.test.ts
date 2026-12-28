import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { resetServerClockForTests } from '@/lib/serverClock';
import { useServerNow } from './useServerNow';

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

describe('useServerNow', () => {
  it('reads the server clock, not the browser one', () => {
    resetServerClockForTests(60_000);
    const { result } = renderHook(() => useServerNow());
    expect(result.current.toISOString()).toBe('2026-06-01T00:01:00.000Z');
  });

  it('ticks every interval', () => {
    const { result } = renderHook(() => useServerNow(2000));
    act(() => vi.advanceTimersByTime(2000));
    expect(result.current.toISOString()).toBe('2026-06-01T00:00:02.000Z');
  });

  it('moves at once when the measured offset changes', () => {
    const { result } = renderHook(() => useServerNow(60_000));
    act(() => resetServerClockForTests(-30_000));
    expect(result.current.toISOString()).toBe('2026-05-31T23:59:30.000Z');
  });

  it('does nothing while disabled', () => {
    const { result } = renderHook(() => useServerNow(1000, false));
    act(() => {
      vi.advanceTimersByTime(5000);
      resetServerClockForTests(60_000);
    });
    expect(result.current.toISOString()).toBe('2026-06-01T00:00:00.000Z');
  });

  it('stops listening on unmount', () => {
    const { result, unmount } = renderHook(() => useServerNow(1000));
    unmount();
    expect(vi.getTimerCount()).toBe(0);
    act(() => resetServerClockForTests(60_000));
    expect(result.current.toISOString()).toBe('2026-06-01T00:00:00.000Z');
  });
});
