import { describe, expect, it } from 'vitest';
import {
  formatCountdown,
  formatScheduledTime,
  parseScheduleTime,
} from './scheduleTime';

// Local time, so the tests hold in any timezone.
const NOW = new Date(2026, 5, 10, 14, 30, 15);

const parse = (input: string) => parseScheduleTime(input, NOW);
const at = (day: number, h: number, m = 0) => new Date(2026, 5, day, h, m);

describe('parseScheduleTime clock times', () => {
  it('parses am/pm times later today', () => {
    expect(parse('3pm')).toEqual(at(10, 15));
    expect(parse('3:45 PM')).toEqual(at(10, 15, 45));
    expect(parse('at 11:05pm')).toEqual(at(10, 23, 5));
  });

  it('parses 24 hour times', () => {
    expect(parse('15:30')).toEqual(at(10, 15, 30));
    expect(parse('23:59')).toEqual(at(10, 23, 59));
  });

  it('rolls times that already passed over to tomorrow', () => {
    expect(parse('9am')).toEqual(at(11, 9));
    expect(parse('14:30')).toEqual(at(11, 14, 30));
  });

  it('handles 12am and 12pm', () => {
    expect(parse('12am')).toEqual(at(11, 0));
    expect(parse('12pm')).toEqual(at(11, 12));
    expect(parse('noon')).toEqual(at(11, 12));
    expect(parse('midnight')).toEqual(at(11, 0));
  });

  it('rejects ambiguous and out-of-range times', () => {
    expect(parse('5')).toBeNull();
    expect(parse('13pm')).toBeNull();
    expect(parse('0am')).toBeNull();
    expect(parse('24:00')).toBeNull();
    expect(parse('10:75')).toBeNull();
  });
});

describe('parseScheduleTime relative times', () => {
  const ahead = (ms: number) => new Date(NOW.getTime() + ms);
  const minute = 60_000;

  it('parses hours and minutes', () => {
    expect(parse('2h')).toEqual(ahead(120 * minute));
    expect(parse('90m')).toEqual(ahead(90 * minute));
    expect(parse('in 1h 30m')).toEqual(ahead(90 * minute));
    expect(parse('2h30m')).toEqual(ahead(150 * minute));
    expect(parse('+1.5h')).toEqual(ahead(90 * minute));
    expect(parse('in 3 hours')).toEqual(ahead(180 * minute));
  });

  it.each([
    ['in 90 min', 90],
    ['in 90 mins', 90],
    ['90 minutes', 90],
    ['in 1 hr', 60],
    ['in 2 hrs 15 min', 135],
    ['1 hour 5 minutes', 65],
  ])('parses %j as %i minutes', (input, minutes) => {
    expect(parse(input)).toEqual(ahead(minutes * minute));
  });

  it('rejects zero and anything beyond 24 hours', () => {
    expect(parse('0m')).toBeNull();
    expect(parse('24h')).toEqual(ahead(24 * 60 * minute));
    expect(parse('25h')).toBeNull();
  });
});

describe('parseScheduleTime junk', () => {
  it.each(['', '   ', 'soon', 'tomorrow', '3 pm tomorrow', 'h', 'in'])(
    'returns null for %j',
    (input) => {
      expect(parse(input)).toBeNull();
    }
  );

  it('ignores case and extra whitespace', () => {
    expect(parse('  IN   2H ')).toEqual(parse('2h'));
  });
});

describe('formatCountdown', () => {
  it('formats hours, minutes and seconds', () => {
    expect(formatCountdown(((3 * 60 + 12) * 60 + 5) * 1000)).toBe('3h 12m 05s');
    expect(formatCountdown((12 * 60 + 5) * 1000)).toBe('12m 05s');
    expect(formatCountdown(5000)).toBe('5s');
  });

  it('rounds partial seconds up and never goes negative', () => {
    expect(formatCountdown(4100)).toBe('5s');
    expect(formatCountdown(-1000)).toBe('0s');
  });
});

describe('formatScheduledTime', () => {
  it('marks times that fall on another day', () => {
    expect(formatScheduledTime(at(10, 15), NOW)).not.toContain('tomorrow');
    expect(formatScheduledTime(at(11, 9), NOW)).toContain('tomorrow');
  });
});
