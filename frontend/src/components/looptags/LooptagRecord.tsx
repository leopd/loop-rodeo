import { useTranslation } from 'react-i18next';
import { AlertTriangle } from 'lucide-react';
import { cn } from '@/lib/utils';
import { useLooptagEvents } from '@/hooks/useLooptags';
import { describeEvent, isWarningEvent } from '@/utils/looptags';

type Props = {
  taskId: string;
  /** Sessions that can be opened from the record. */
  sessionIds: ReadonlySet<string>;
  onOpenSession?: (sessionId: string) => void;
};

/** The card's looptag record, newest last, as a compact log. */
export function LooptagRecord({ taskId, sessionIds, onOpenSession }: Props) {
  const { t } = useTranslation('looptags');
  const { data: events = [] } = useLooptagEvents(taskId);

  if (events.length === 0) {
    return <p className="text-xs text-muted-foreground">{t('record.empty')}</p>;
  }

  return (
    <ol className="max-h-48 overflow-y-auto space-y-0.5 font-mono text-xs">
      {events.map((e) => {
        const warn = isWarningEvent(e);
        const sessionId = e.session_id;
        return (
          <li
            key={e.id}
            className={cn(
              'flex items-start gap-2',
              warn && 'text-amber-700 dark:text-amber-400'
            )}
          >
            <span className="shrink-0 text-muted-foreground">
              {new Date(e.created_at).toLocaleTimeString()}
            </span>
            {warn && <AlertTriangle className="h-3 w-3 mt-0.5 shrink-0" />}
            <span className="flex-1">{describeEvent(e)}</span>
            {sessionId && sessionIds.has(sessionId) && onOpenSession && (
              <button
                type="button"
                className="shrink-0 underline text-violet-700 dark:text-violet-300"
                onClick={() => onOpenSession(sessionId)}
              >
                {t('record.openAgent')}
              </button>
            )}
          </li>
        );
      })}
    </ol>
  );
}
