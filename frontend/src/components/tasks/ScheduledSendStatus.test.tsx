import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (_key: string, fallback: string, vars?: Record<string, string>) =>
      fallback.replace(/{{(\w+)}}/g, (_, k) => vars?.[k] ?? ''),
  }),
}));

import { ScheduledSendStatus } from './ScheduledSendStatus';
import { resetServerClockForTests } from '@/lib/serverClock';

const NOW = new Date('2026-06-10T12:00:00Z');

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  resetServerClockForTests();
});

const status = () => screen.getByTestId('scheduled-send-status').textContent;
const inFuture = (ms: number) => new Date(NOW.getTime() + ms).toISOString();

describe('ScheduledSendStatus', () => {
  it('counts down every second', () => {
    render(
      <ScheduledSendStatus
        scheduledFor={inFuture(2 * 3600_000 + 5_000)}
        onCancel={vi.fn()}
      />
    );
    expect(status()).toBe('Sending in 2h 00m 05s');

    act(() => {
      vi.advanceTimersByTime(3000);
    });
    expect(status()).toBe('Sending in 2h 00m 02s');
  });

  it('draws one box around the clock, the countdown and the cancel button', () => {
    render(
      <ScheduledSendStatus scheduledFor={inFuture(60_000)} onCancel={vi.fn()} />
    );
    const box = screen.getByTestId('scheduled-send-status');

    expect(box.className).toContain('border');
    expect(box.querySelector('svg')).not.toBeNull();
    expect(box.textContent).toBe('Sending in 1m 00s');
    expect(
      box.contains(
        screen.getByRole('button', { name: 'Cancel scheduled send' })
      )
    ).toBe(true);
  });

  it('counts down on the server clock, which is what will send it', () => {
    // Due in ten minutes by the server's clock, which runs seven hours fast.
    const sevenHours = 7 * 3600_000;
    resetServerClockForTests(sevenHours);
    render(
      <ScheduledSendStatus
        scheduledFor={inFuture(sevenHours + 10 * 60_000)}
        onCancel={vi.fn()}
      />
    );

    expect(status()).toContain('Sending in 10m 00s');
  });

  it('says it is sending once the time has passed', () => {
    render(
      <ScheduledSendStatus scheduledFor={inFuture(-1000)} onCancel={vi.fn()} />
    );
    expect(status()).toBe('Sending…');
  });

  it('reports a failed send', () => {
    render(
      <ScheduledSendStatus
        scheduledFor={inFuture(-1000)}
        error="quota exceeded"
        onCancel={vi.fn()}
      />
    );
    expect(status()).toBe('Scheduled send failed');
    expect(
      screen.getByTestId('scheduled-send-status').getAttribute('title')
    ).toBe('quota exceeded');
  });

  it('cancels', () => {
    const onCancel = vi.fn();
    render(
      <ScheduledSendStatus
        scheduledFor={inFuture(60_000)}
        onCancel={onCancel}
      />
    );
    fireEvent.click(
      screen.getByRole('button', { name: 'Cancel scheduled send' })
    );
    expect(onCancel).toHaveBeenCalledTimes(1);
  });
});
