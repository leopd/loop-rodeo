import { describe, expect, it } from 'vitest';

import { formatRelativeTime } from './date';

const now = new Date('2026-06-01T12:00:00Z');
const ago = (ms: number) => new Date(now.getTime() - ms).toISOString();

const SEC = 1000;
const MIN = 60 * SEC;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;

describe('formatRelativeTime', () => {
  it.each([
    [0, 'just now'],
    [59 * SEC, 'just now'],
    [MIN, '1m ago'],
    [59 * MIN + 59 * SEC, '59m ago'],
    [HOUR, '1h ago'],
    [23 * HOUR + 59 * MIN, '23h ago'],
    [DAY, '1d ago'],
    [45 * DAY, '45d ago'],
  ])('%i ms ago reads "%s"', (ms, expected) => {
    expect(formatRelativeTime(ago(ms), now)).toBe(expected);
  });

  it('treats a time slightly in the future as just now', () => {
    expect(formatRelativeTime(ago(-5 * SEC), now)).toBe('just now');
  });

  it('accepts timestamps without fractional seconds or with an offset', () => {
    expect(formatRelativeTime('2026-06-01T11:55:00Z', now)).toBe('5m ago');
    expect(formatRelativeTime('2026-06-01T13:55:00+02:00', now)).toBe('5m ago');
  });
});
