import { useState } from 'react';
import { AlarmClock, Loader2 } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from '@/components/ui/popover';
import { useNow } from '@/hooks/useNow';
import { toServerTime } from '@/lib/serverClock';
import {
  formatCountdown,
  formatScheduledTime,
  parseScheduleTime,
} from '@/utils/scheduleTime';

interface ScheduleSendButtonProps {
  /** Disabled when there is nothing to send. */
  disabled?: boolean;
  isLoading?: boolean;
  /** Schedule the message for the given time. */
  onSchedule: (scheduledFor: Date) => Promise<void>;
}

export function ScheduleSendButton({
  disabled,
  isLoading,
  onSchedule,
}: ScheduleSendButtonProps) {
  const { t } = useTranslation('tasks');
  const [open, setOpen] = useState(false);
  const [text, setText] = useState('');
  const [error, setError] = useState<string | null>(null);
  const now = useNow(1000, open);

  const target = parseScheduleTime(text, now);
  const hasText = text.trim().length > 0;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    // Re-parse at submit time so a relative time is measured from the click.
    const scheduledFor = parseScheduleTime(text, new Date());
    if (!scheduledFor) return;
    setError(null);
    try {
      // The user picked a time on their own clock; the server will wait for
      // it on its clock.
      await onSchedule(toServerTime(scheduledFor));
      setOpen(false);
      setText('');
    } catch (err) {
      console.error('Failed to schedule follow-up:', err);
      setError(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <Popover open={open} onOpenChange={setOpen}>
      <PopoverTrigger asChild>
        <Button
          size="sm"
          variant="outline"
          disabled={disabled || isLoading}
          aria-label={t('followUp.scheduleSend', 'Send later')}
          title={t('followUp.scheduleSend', 'Send later')}
        >
          {isLoading ? (
            <Loader2 className="animate-spin h-4 w-4" />
          ) : (
            <AlarmClock className="h-4 w-4" />
          )}
        </Button>
      </PopoverTrigger>
      <PopoverContent>
        <form onSubmit={handleSubmit} className="flex flex-col gap-2">
          <label className="text-sm font-medium" htmlFor="schedule-send-time">
            {t('followUp.scheduleSend', 'Send later')}
          </label>
          <Input
            id="schedule-send-time"
            autoFocus
            value={text}
            onChange={(e) => {
              setText(e.target.value);
              setError(null);
            }}
            placeholder={t(
              'followUp.schedulePlaceholder',
              '3pm, 15:30, in 2h, 90m'
            )}
          />
          <p
            className="text-xs text-muted-foreground min-h-4"
            data-testid="schedule-preview"
          >
            {!hasText
              ? t(
                  'followUp.scheduleHint',
                  'Within the next 24 hours, in your local time'
                )
              : target
                ? t(
                    'followUp.schedulePreview',
                    'Sends at {{time}} (in {{countdown}})',
                    {
                      time: formatScheduledTime(target, now),
                      countdown: formatCountdown(
                        target.getTime() - now.getTime()
                      ),
                    }
                  )
                : t('followUp.scheduleInvalid', "Can't understand that time")}
          </p>
          {error && (
            <p className="text-xs text-destructive" role="alert">
              {error}
            </p>
          )}
          <Button type="submit" size="sm" disabled={!target || isLoading}>
            {t('followUp.scheduleConfirm', 'Schedule')}
          </Button>
        </form>
      </PopoverContent>
    </Popover>
  );
}
