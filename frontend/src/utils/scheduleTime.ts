const MS_PER_MINUTE = 60_000;
const MS_PER_HOUR = 60 * MS_PER_MINUTE;
const MAX_AHEAD_MS = 24 * MS_PER_HOUR;

const RELATIVE_UNIT = '(?:h|hr|hrs|hours?|m|min|mins|minutes?)';
const RELATIVE_PART = new RegExp(
  `(\\d+(?:\\.\\d+)?)\\s*(${RELATIVE_UNIT})(?![a-z])`,
  'g'
);
const RELATIVE_FULL = new RegExp(
  `^(?:(?:in|\\+)\\s*)?(?:\\d+(?:\\.\\d+)?\\s*${RELATIVE_UNIT}\\s*)+$`
);
const CLOCK = /^(?:at\s+)?(\d{1,2})(?::(\d{2}))?\s*(am|pm|a|p)?$/;

function parseRelative(text: string, now: Date): Date | null {
  if (!RELATIVE_FULL.test(text)) return null;
  let ms = 0;
  for (const [, amount, unit] of text.matchAll(RELATIVE_PART)) {
    ms +=
      parseFloat(amount) * (unit.startsWith('h') ? MS_PER_HOUR : MS_PER_MINUTE);
  }
  ms = Math.round(ms);
  if (ms <= 0 || ms > MAX_AHEAD_MS) return null;
  return new Date(now.getTime() + ms);
}

function parseClock(text: string, now: Date): Date | null {
  let hours: number;
  let minutes = 0;

  if (text === 'noon') {
    hours = 12;
  } else if (text === 'midnight') {
    hours = 0;
  } else {
    const match = CLOCK.exec(text);
    if (!match) return null;
    const [, h, m, meridiem] = match;
    // A bare number like "5" is ambiguous between am and pm, so require
    // either a minutes part (24h clock) or an explicit am/pm.
    if (m === undefined && !meridiem) return null;
    hours = parseInt(h, 10);
    minutes = m === undefined ? 0 : parseInt(m, 10);
    if (minutes > 59) return null;
    if (meridiem) {
      if (hours < 1 || hours > 12) return null;
      const pm = meridiem.startsWith('p');
      hours = (hours % 12) + (pm ? 12 : 0);
    } else if (hours > 23) {
      return null;
    }
  }

  const target = new Date(now);
  target.setHours(hours, minutes, 0, 0);
  // A time that has already passed today means tomorrow. Compare the instant
  // itself so a DST change between the two days still lands on the wall clock.
  if (target.getTime() <= now.getTime()) {
    target.setDate(target.getDate() + 1);
    target.setHours(hours, minutes, 0, 0);
  }
  return target.getTime() - now.getTime() <= MAX_AHEAD_MS ? target : null;
}

/**
 * Parse a short, human-typed time within the next 24 hours, in the local
 * timezone. Accepts clock times ("3pm", "3:30 pm", "15:30", "noon",
 * "midnight", optionally prefixed with "at") and relative times ("2h", "90m",
 * "in 1h 30m", "+1.5h"). A clock time that has already passed today means
 * tomorrow. Returns null if the text isn't understood.
 */
export function parseScheduleTime(input: string, now: Date): Date | null {
  const text = input.trim().toLowerCase().replace(/\s+/g, ' ');
  if (!text) return null;
  return parseRelative(text, now) ?? parseClock(text, now);
}

/** Format a duration as "3h 12m 05s", "12m 05s" or "5s". */
export function formatCountdown(ms: number): string {
  const totalSeconds = Math.max(0, Math.ceil(ms / 1000));
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  const pad = (n: number) => String(n).padStart(2, '0');
  if (hours > 0) return `${hours}h ${pad(minutes)}m ${pad(seconds)}s`;
  if (minutes > 0) return `${minutes}m ${pad(seconds)}s`;
  return `${seconds}s`;
}

/** Format a scheduled time as "3:00 PM", adding "tomorrow" if it's not today. */
export function formatScheduledTime(date: Date, now: Date): string {
  const time = date.toLocaleTimeString(undefined, {
    hour: 'numeric',
    minute: '2-digit',
  });
  return date.toDateString() === now.toDateString() ? time : `${time} tomorrow`;
}
