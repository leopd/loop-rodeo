import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, fallback?: string) => fallback ?? key,
  }),
}));

import { ScheduleSendButton } from './ScheduleSendButton';
import { resetServerClockForTests } from '@/lib/serverClock';

afterEach(() => {
  cleanup();
  resetServerClockForTests();
});

const openPopover = () => {
  const trigger = screen.getByRole('button', { name: 'Send later' });
  fireEvent.click(trigger);
  return screen.getByLabelText('Send later', { selector: 'input' });
};

const confirmButton = () =>
  screen.getByRole('button', { name: 'Schedule' }) as HTMLButtonElement;

describe('ScheduleSendButton', () => {
  it('is disabled when there is nothing to send', () => {
    render(<ScheduleSendButton disabled onSchedule={vi.fn()} />);

    expect(
      (screen.getByRole('button', { name: 'Send later' }) as HTMLButtonElement)
        .disabled
    ).toBe(true);
  });

  it('keeps Schedule disabled until the text parses', () => {
    render(<ScheduleSendButton onSchedule={vi.fn()} />);
    const input = openPopover();

    expect(confirmButton().disabled).toBe(true);

    fireEvent.change(input, { target: { value: 'whenever' } });
    expect(confirmButton().disabled).toBe(true);
    expect(screen.getByTestId('schedule-preview').textContent).toBe(
      "Can't understand that time"
    );

    fireEvent.change(input, { target: { value: 'in 2h' } });
    expect(confirmButton().disabled).toBe(false);
    expect(screen.getByTestId('schedule-preview').textContent).toContain(
      'Sends at'
    );
  });

  it('schedules the parsed time', async () => {
    const onSchedule = vi.fn().mockResolvedValue(undefined);
    render(<ScheduleSendButton onSchedule={onSchedule} />);
    const before = Date.now();

    fireEvent.change(openPopover(), { target: { value: '90m' } });
    fireEvent.click(confirmButton());

    await vi.waitFor(() => expect(onSchedule).toHaveBeenCalledTimes(1));
    const scheduledFor: Date = onSchedule.mock.calls[0][0];
    const offset = scheduledFor.getTime() - before;
    expect(offset).toBeGreaterThanOrEqual(90 * 60_000);
    expect(offset).toBeLessThan(90 * 60_000 + 5_000);
  });

  it('schedules on the server clock when it differs from the browser one', async () => {
    // The server will fire the send when *its* clock reaches the time, so
    // "in 90m" has to be 90 minutes from the server's now.
    const sevenHours = 7 * 60 * 60_000;
    resetServerClockForTests(sevenHours);
    const onSchedule = vi.fn().mockResolvedValue(undefined);
    render(<ScheduleSendButton onSchedule={onSchedule} />);
    const before = Date.now();

    fireEvent.change(openPopover(), { target: { value: '90m' } });
    fireEvent.click(confirmButton());

    await vi.waitFor(() => expect(onSchedule).toHaveBeenCalledTimes(1));
    const scheduledFor: Date = onSchedule.mock.calls[0][0];
    const offset = scheduledFor.getTime() - before;
    expect(offset).toBeGreaterThanOrEqual(sevenHours + 90 * 60_000);
    expect(offset).toBeLessThan(sevenHours + 90 * 60_000 + 5_000);
  });

  it.each(['in 2h', 'in 90 min', '3:30pm'])('submits %j', async (text) => {
    const onSchedule = vi.fn().mockResolvedValue(undefined);
    render(<ScheduleSendButton onSchedule={onSchedule} />);

    fireEvent.change(openPopover(), { target: { value: text } });
    fireEvent.click(confirmButton());

    await vi.waitFor(() => expect(onSchedule).toHaveBeenCalledTimes(1));
    expect(onSchedule.mock.calls[0][0]).toBeInstanceOf(Date);
  });

  it('shows why scheduling failed', async () => {
    const onSchedule = vi.fn().mockRejectedValue(new Error('Server said no'));
    vi.spyOn(console, 'error').mockImplementation(() => {});
    render(<ScheduleSendButton onSchedule={onSchedule} />);

    fireEvent.change(openPopover(), { target: { value: '1h' } });
    fireEvent.click(confirmButton());

    expect((await screen.findByRole('alert')).textContent).toBe(
      'Server said no'
    );
  });

  it('stays open when scheduling fails', async () => {
    const onSchedule = vi.fn().mockRejectedValue(new Error('nope'));
    vi.spyOn(console, 'error').mockImplementation(() => {});
    render(<ScheduleSendButton onSchedule={onSchedule} />);

    fireEvent.change(openPopover(), { target: { value: '1h' } });
    fireEvent.click(confirmButton());

    await vi.waitFor(() => expect(onSchedule).toHaveBeenCalled());
    expect(screen.queryByRole('button', { name: 'Schedule' })).not.toBeNull();
  });
});
