/**
 * When things happened in the conversation: when a prompt was sent, when the
 * agent finished answering it, and how long a run has been going. All of it
 * comes from the execution process that ran the prompt.
 */
import { useTranslation } from 'react-i18next';
import type { ExecutionProcess } from 'shared/types';
import { useExecutionProcessesContext } from '@/contexts/ExecutionProcessesContext';
import { useTurnEndingAt } from '@/contexts/TurnCollapseContext';
import { useSharedServerNow } from '@/hooks/useSharedServerNow';
import { useServerNow } from '@/hooks/useServerNow';
import { RelativeTime } from '@/components/common/RelativeTime';
import { formatRunningFor, runningForMs } from '@/utils/backgroundProcesses';
import { formatAbsoluteTime, formatRelativeTime } from '@/utils/date';

function useExecutionProcess(id: string): ExecutionProcess | undefined {
  return useExecutionProcessesContext().executionProcessesByIdAll[id];
}

/** When the prompt run by `processId` was sent. */
export function PromptTime({ processId }: { processId: string }) {
  const process = useExecutionProcess(processId);
  if (!process) return null;
  return (
    <RelativeTime
      date={process.started_at}
      className="text-xs text-timestamp"
    />
  );
}

/** Below the last row of a turn: when its agent run ended, and how long it took. */
export function TurnEnd({ rowKey }: { rowKey: string }) {
  const processId = useTurnEndingAt(rowKey);
  return processId ? <TurnEndTime processId={processId} /> : null;
}

function TurnEndTime({ processId }: { processId: string }) {
  const { t } = useTranslation('tasks');
  const now = useSharedServerNow();
  const process = useExecutionProcess(processId);
  if (!process?.completed_at || process.status === 'running') return null;

  const took = runningForMs(process.started_at, new Date(process.completed_at));
  return (
    <div className="px-4 pb-2 text-xs text-timestamp">
      <time
        dateTime={process.completed_at}
        title={formatAbsoluteTime(process.completed_at)}
      >
        {t(`conversation.turn.${process.status}`, {
          ago: formatRelativeTime(process.completed_at, now),
          duration: formatRunningFor(took ?? 0),
        })}
      </time>
    </div>
  );
}

/** How long the run behind `processId` has been going, while it is. */
export function RunningFor({ processId }: { processId: string }) {
  const { t } = useTranslation('tasks');
  const process = useExecutionProcess(processId);
  // Seconds matter for the first minute of a run, so tick faster than the
  // shared clock; there is only ever one of these on screen.
  const now = useServerNow(1000, process?.status === 'running');
  if (process?.status !== 'running') return null;

  const ms = runningForMs(process.started_at, now);
  if (ms === null) return null;
  return (
    <div className="pt-2 text-xs text-timestamp tabular-nums">
      {t('conversation.turn.runningFor', {
        duration: formatRunningFor(ms),
      })}
    </div>
  );
}
