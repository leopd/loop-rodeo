import { fromServerTime } from '@/lib/serverClock';

/**
 * Format a date string as "Jan 5, 10:30 AM".
 */
export function formatDateShortWithTime(dateString: string): string {
  const date = new Date(dateString);
  return date.toLocaleDateString(undefined, {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
}

/**
 * Format a date string as a relative time (e.g., "just now", "5m ago", "2h ago", "3d ago").
 * Times slightly in the future (clock skew) also read "just now".
 */
export function formatRelativeTime(
  dateString: string,
  now: Date = new Date()
): string {
  const date = new Date(dateString);
  const diffMs = now.getTime() - date.getTime();
  const diffSecs = Math.floor(diffMs / 1000);
  const diffMins = Math.floor(diffSecs / 60);
  const diffHours = Math.floor(diffMins / 60);
  const diffDays = Math.floor(diffHours / 24);

  if (diffSecs < 60) return 'just now';
  if (diffMins < 60) return `${diffMins}m ago`;
  if (diffHours < 24) return `${diffHours}h ago`;
  return `${diffDays}d ago`;
}

/**
 * Format a server timestamp as a full local date and time, for tooltips: as
 * the browser's clock would have shown it, which is the clock the user sees.
 */
export function formatAbsoluteTime(dateString: string): string {
  return fromServerTime(new Date(dateString)).toLocaleString(undefined, {
    dateStyle: 'medium',
    timeStyle: 'short',
  });
}
