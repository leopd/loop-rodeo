import { useSharedServerNow } from '@/hooks/useSharedServerNow';
import { formatAbsoluteTime, formatRelativeTime } from '@/utils/date';

interface RelativeTimeProps {
  /** ISO timestamp. */
  date: string;
  className?: string;
}

/** "5m ago", kept current, with the exact time on hover. */
export function RelativeTime({ date, className }: RelativeTimeProps) {
  const now = useSharedServerNow();
  return (
    <time
      dateTime={date}
      title={formatAbsoluteTime(date)}
      className={className}
    >
      {formatRelativeTime(date, now)}
    </time>
  );
}
