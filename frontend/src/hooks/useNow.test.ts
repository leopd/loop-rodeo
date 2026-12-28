import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { useNow } from './useNow';

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date('2026-06-01T00:00:00Z'));
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('useNow', () => {
  it('ticks every interval', () => {
    const { result } = renderHook(() => useNow(5000));
    expect(result.current.toISOString()).toBe('2026-06-01T00:00:00.000Z');
    act(() => vi.advanceTimersByTime(4999));
    expect(result.current.toISOString()).toBe('2026-06-01T00:00:00.000Z');
    act(() => vi.advanceTimersByTime(1));
    expect(result.current.toISOString()).toBe('2026-06-01T00:00:05.000Z');
  });

  it('stands still while disabled, and catches up when enabled', () => {
    const { result, rerender } = renderHook(
      ({ enabled }) => useNow(1000, enabled),
      { initialProps: { enabled: false } }
    );
    act(() => vi.advanceTimersByTime(10_000));
    expect(result.current.toISOString()).toBe('2026-06-01T00:00:00.000Z');

    rerender({ enabled: true });
    expect(result.current.toISOString()).toBe('2026-06-01T00:00:10.000Z');
  });

  it('stops its timer on unmount', () => {
    const { unmount } = renderHook(() => useNow(1000));
    expect(vi.getTimerCount()).toBe(1);
    unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
});
