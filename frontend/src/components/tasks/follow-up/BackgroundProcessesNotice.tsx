import { useState } from 'react';
import { ChevronDown, ChevronRight, Loader2, Terminal } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { BackgroundProcess } from 'shared/types';
import { Button } from '@/components/ui/button';
import { useServerNow } from '@/hooks/useServerNow';
import {
  extractAgentCommand,
  formatRunningFor,
  longestRunningMs,
  runningForMs,
} from '@/utils/backgroundProcesses';

interface BackgroundProcessesNoticeProps {
  processes: BackgroundProcess[];
  stopping: boolean;
  onStop: () => void;
  /** Seam for tests; defaults to a clock that ticks every second. */
  now?: Date;
}

/**
 * "N background processes running · 3h 12m · Stop": what the agent left
 * running, how long the oldest of it has been going, and a way to end it all.
 * Expanded, each command is shown in full with its own running time, so a job
 * that should have finished hours ago stands out.
 */
export function BackgroundProcessesNotice({
  processes,
  stopping,
  onStop,
  now,
}: BackgroundProcessesNoticeProps) {
  const { t } = useTranslation('tasks');
  const [expanded, setExpanded] = useState(false);
  const clock = useServerNow(1000, now === undefined && processes.length > 0);
  const at = now ?? clock;

  if (processes.length === 0) return null;

  const Chevron = expanded ? ChevronDown : ChevronRight;
  const longest = longestRunningMs(processes, at);

  return (
    <div
      className="rounded-md border bg-muted/50 text-sm"
      data-testid="background-processes"
    >
      <div className="flex items-center gap-2 pl-2.5 pr-1 py-1 h-9">
        <Terminal className="h-4 w-4 shrink-0 text-muted-foreground" />
        <button
          type="button"
          className="flex items-center gap-1 min-w-0 hover:underline"
          onClick={() => setExpanded((e) => !e)}
          aria-expanded={expanded}
        >
          <span className="truncate">
            {t('followUp.backgroundProcesses', {
              count: processes.length,
            })}
          </span>
          <Chevron className="h-3.5 w-3.5 shrink-0" />
        </button>
        {longest !== null && (
          <span
            className="tabular-nums text-muted-foreground whitespace-nowrap"
            title={t('followUp.backgroundProcessesRunningFor', {
              duration: formatRunningFor(longest),
            })}
            data-testid="background-processes-longest"
          >
            {formatRunningFor(longest)}
          </span>
        )}
        <Button
          size="sm"
          variant="ghost"
          className="h-7 ml-auto"
          onClick={onStop}
          disabled={stopping}
        >
          {stopping ? (
            <>
              <Loader2 className="animate-spin h-3.5 w-3.5 mr-1" />
              {t('followUp.backgroundProcessesStopping')}
            </>
          ) : (
            t('followUp.backgroundProcessesStop')
          )}
        </Button>
      </div>
      {expanded && (
        <ul className="border-t px-2.5 py-1.5 space-y-1 text-xs">
          {processes.map((p) => {
            const ms = runningForMs(p.started_at, at);
            return (
              <li key={p.pid} className="flex gap-3">
                <span className="w-14 shrink-0 tabular-nums text-muted-foreground">
                  {ms === null ? '' : formatRunningFor(ms)}
                </span>
                <code className="min-w-0 whitespace-pre-wrap break-all font-mono">
                  {extractAgentCommand(p.command)}
                </code>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
