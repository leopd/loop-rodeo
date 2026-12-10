import { useState } from 'react';
import { ChevronDown, ChevronRight, Loader2, Terminal } from 'lucide-react';
import { useTranslation } from 'react-i18next';
import type { BackgroundProcess } from 'shared/types';
import { Button } from '@/components/ui/button';
import { backgroundProcessLabel } from '@/utils/backgroundProcesses';

interface BackgroundProcessesNoticeProps {
  processes: BackgroundProcess[];
  stopping: boolean;
  onStop: () => void;
}

/**
 * "N background processes running · Stop": what the agent left running that
 * Stop on the agent doesn't touch, with a way to end it all.
 */
export function BackgroundProcessesNotice({
  processes,
  stopping,
  onStop,
}: BackgroundProcessesNoticeProps) {
  const { t } = useTranslation('tasks');
  const [expanded, setExpanded] = useState(false);

  if (processes.length === 0) return null;

  const Chevron = expanded ? ChevronDown : ChevronRight;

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
        <ul className="border-t px-2.5 py-1.5 space-y-0.5 font-mono text-xs text-muted-foreground">
          {processes.map((p) => (
            <li key={p.pid} className="truncate" title={p.command}>
              {backgroundProcessLabel(p.command)}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
