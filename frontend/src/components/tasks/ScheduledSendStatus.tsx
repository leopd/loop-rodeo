import { AlarmClock, Loader2, X } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { useServerNow } from '@/hooks/useServerNow';
import { formatCountdown } from '@/utils/scheduleTime';

interface ScheduledSendStatusProps {
  /** ISO timestamp the message will be sent at. */
  scheduledFor: string;
  /** Set when the server tried to send the message and failed. */
  error?: string | null;
  isLoading?: boolean;
  onCancel: () => void;
}

/** Countdown to a scheduled send, with a button to cancel it. */
export function ScheduledSendStatus({
  scheduledFor,
  error,
  isLoading,
  onCancel,
}: ScheduledSendStatusProps) {
  const { t } = useTranslation('tasks');
  const now = useServerNow(1000);
  const remaining = new Date(scheduledFor).getTime() - now.getTime();

  const label = error
    ? t('followUp.scheduledFailed', 'Scheduled send failed')
    : remaining > 0
      ? t('followUp.scheduledIn', 'Sending in {{countdown}}', {
          countdown: formatCountdown(remaining),
        })
      : t('followUp.scheduledSending', 'Sending…');

  return (
    <div
      className="flex items-center gap-2 rounded-md border bg-muted/50 pl-2.5 pr-1 py-1 h-9 text-sm"
      data-testid="scheduled-send-status"
      title={error ?? undefined}
    >
      <AlarmClock
        className={cn(
          'h-4 w-4 shrink-0',
          error ? 'text-destructive' : 'text-muted-foreground'
        )}
      />
      <span className="tabular-nums whitespace-nowrap">{label}</span>
      <Button
        size="sm"
        variant="ghost"
        className="h-7 w-7 p-0"
        onClick={onCancel}
        disabled={isLoading}
        aria-label={t('followUp.cancelSchedule', 'Cancel scheduled send')}
      >
        {isLoading ? (
          <Loader2 className="animate-spin h-4 w-4" />
        ) : (
          <X className="h-4 w-4" />
        )}
      </Button>
    </div>
  );
}
