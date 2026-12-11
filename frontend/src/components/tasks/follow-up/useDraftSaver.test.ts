import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useDraftSaver } from './useDraftSaver';

beforeEach(() => vi.useFakeTimers());

const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

// A save that takes `ms` to land, recording when it started and finished
function slowSave(log: string[], ms: number) {
  return (value: string) => {
    log.push(`start ${value}`);
    return new Promise<void>((resolve) =>
      setTimeout(() => {
        log.push(`done ${value}`);
        resolve();
      }, ms)
    );
  };
}

describe('useDraftSaver', () => {
  it('debounces scheduled saves to the last value', async () => {
    const log: string[] = [];
    const { result } = renderHook(() => useDraftSaver(slowSave(log, 0), 500));
    act(() => result.current.schedule('a'));
    await advance(300);
    act(() => result.current.schedule('ab'));
    await advance(499);
    expect(log).toEqual([]);
    await advance(1);
    expect(log).toEqual(['start ab']);
  });

  it('flush supersedes a scheduled save', async () => {
    const log: string[] = [];
    const { result } = renderHook(() => useDraftSaver(slowSave(log, 0), 500));
    act(() => result.current.schedule('a'));
    act(() => void result.current.flush('ab'));
    await advance(1000);
    expect(log).toEqual(['start ab', 'done ab']);
  });

  it('flush waits for a save already in flight, and saves run in order', async () => {
    const log: string[] = [];
    const { result } = renderHook(() => useDraftSaver(slowSave(log, 100), 500));
    act(() => result.current.schedule('a'));
    await advance(500); // 'a' now in flight
    let flushed = false;
    act(() => {
      result.current.flush('ab').then(() => (flushed = true));
    });
    await advance(150);
    expect(flushed).toBe(false);
    await advance(50);
    expect(flushed).toBe(true);
    expect(log).toEqual(['start a', 'done a', 'start ab', 'done ab']);
  });

  it('keeps going after a failed save', async () => {
    const save = vi
      .fn<(v: string) => Promise<void>>()
      .mockRejectedValueOnce(new Error('offline'))
      .mockResolvedValue(undefined);
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { result } = renderHook(() => useDraftSaver(save, 500));
    await act(() => result.current.flush('a'));
    await act(() => result.current.flush('ab'));
    expect(save.mock.calls).toEqual([['a'], ['ab']]);
  });
});
