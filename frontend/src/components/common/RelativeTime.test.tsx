import { act, cleanup, render } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { RelativeTime } from './RelativeTime';
import { SHARED_NOW_INTERVAL_MS } from '@/hooks/useSharedNow';

beforeEach(() => {
  vi.useFakeTimers({ now: new Date('2026-06-01T12:00:00Z') });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('RelativeTime', () => {
  it('shows the relative time, with the exact time for machines and on hover', () => {
    const { container } = render(<RelativeTime date="2026-06-01T11:55:00Z" />);
    const time = container.querySelector('time')!;

    expect(time.textContent).toBe('5m ago');
    expect(time.getAttribute('dateTime')).toBe('2026-06-01T11:55:00Z');
    expect(time.getAttribute('title')).toBeTruthy();
  });

  it('runs every label off one timer, and stops it when the last one goes', () => {
    const first = render(<RelativeTime date="2026-06-01T11:55:00Z" />);
    const second = render(<RelativeTime date="2026-06-01T10:00:00Z" />);

    expect(vi.getTimerCount()).toBe(1);

    act(() => {
      vi.advanceTimersByTime(2 * SHARED_NOW_INTERVAL_MS);
    });
    expect(first.container.textContent).toBe('6m ago');
    expect(second.container.textContent).toBe('2h ago');

    first.unmount();
    expect(vi.getTimerCount()).toBe(1);
    second.unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it('is up to date when it mounts after the clock was idle', () => {
    render(<RelativeTime date="2026-06-01T11:55:00Z" />).unmount();
    vi.setSystemTime(new Date('2026-06-01T13:00:00Z'));

    const { container } = render(<RelativeTime date="2026-06-01T11:55:00Z" />);

    expect(container.textContent).toBe('1h ago');
  });
});
