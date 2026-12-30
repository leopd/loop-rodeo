import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  AlertTriangle,
  ChevronLeft,
  ChevronRight,
  History,
  MoreHorizontal,
  Plus,
  X,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { cn } from '@/lib/utils';
import type { AttachedLooptag, Session } from 'shared/types';
import { useLooptagMutations, useTaskLooptags } from '@/hooks/useLooptags';
import {
  attachOptions,
  describeModelProblem,
  looptagSessions,
  scopeLabel,
} from '@/utils/looptags';
import { LooptagRecord } from './LooptagRecord';

type Props = {
  taskId: string;
  /** The attempt's sessions; looptag agents among them get tabs. */
  sessions?: readonly Session[];
  /** The looptag agent session on screen; `undefined` is the main agent. */
  selectedSessionId?: string;
  onSelectSession?: (sessionId: string | undefined) => void;
};

/**
 * The card's looptags, in the order they act, with what can be attached,
 * the record, and tabs for the looptag agents' conversations. Renders
 * nothing while looptags are turned off.
 */
export function LooptagBar({
  taskId,
  sessions = [],
  selectedSessionId,
  onSelectSession,
}: Props) {
  const { t } = useTranslation('looptags');
  const { data } = useTaskLooptags(taskId);
  const { attach, detach, move } = useLooptagMutations(taskId);
  const [showRecord, setShowRecord] = useState(false);

  if (!data?.enabled) return null;

  const options = attachOptions(data.available, data.attached);
  const agents = looptagSessions(sessions);
  const runningIds = new Set(
    data.attached.flatMap((a) =>
      a.running_session_id ? [a.running_session_id] : []
    )
  );
  const error = attach.error ?? detach.error ?? move.error;

  return (
    <div className="border-b bg-background px-3 py-2 space-y-2 text-sm">
      <div className="flex items-center gap-2 flex-wrap">
        <span
          className="font-medium text-muted-foreground"
          title={t('bar.orderHint')}
        >
          {t('bar.label')}
        </span>
        {data.attached.length === 0 && (
          <span className="text-muted-foreground">{t('bar.empty')}</span>
        )}
        {data.attached.map((a, i) => (
          <LooptagChip
            key={a.id}
            looptag={a}
            index={i}
            count={data.attached.length}
            onMove={(position) => move.mutate({ name: a.name, position })}
            onDetach={() => detach.mutate(a.name)}
          />
        ))}
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button
              variant="ghost"
              size="sm"
              className="h-7 px-2"
              aria-label={t('bar.add')}
            >
              <Plus className="h-4 w-4" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="start" className="max-w-sm">
            <DropdownMenuLabel>{t('bar.add')}</DropdownMenuLabel>
            <DropdownMenuSeparator />
            {options.length === 0 && (
              <DropdownMenuItem disabled>
                {t('bar.noneAvailable')}
              </DropdownMenuItem>
            )}
            {options.map((o) => (
              <DropdownMenuItem
                key={o.summary.qualified_name}
                onSelect={() => attach.mutate(o.name)}
                className="flex flex-col items-start gap-0.5"
              >
                <span className="font-medium">
                  {o.name}{' '}
                  <span className="text-xs text-muted-foreground">
                    {scopeLabel(o.summary.scope)}
                  </span>
                </span>
                {o.summary.description && (
                  <span className="text-xs text-muted-foreground">
                    {o.summary.description}
                  </span>
                )}
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
        <Button
          variant="ghost"
          size="sm"
          className="h-7 px-2 ml-auto"
          onClick={() => setShowRecord((v) => !v)}
        >
          <History className="h-4 w-4 mr-1" />
          {showRecord ? t('bar.hideRecord') : t('bar.record')}
        </Button>
      </div>

      {error && (
        <p className="text-xs text-destructive">
          {t('bar.attachFailed', { error: error.message })}
        </p>
      )}
      {data.older_attempts > 0 && data.attached.length > 0 && (
        <p className="text-xs text-muted-foreground">
          {t('bar.olderAttempts')}
        </p>
      )}

      {agents.length > 0 && onSelectSession && (
        <div className="flex items-center gap-1 flex-wrap" role="tablist">
          <SessionTab
            selected={!selectedSessionId}
            onClick={() => onSelectSession(undefined)}
          >
            {t('sessions.main')}
          </SessionTab>
          {agents.map((s) => (
            <SessionTab
              key={s.id}
              looptag
              selected={selectedSessionId === s.id}
              running={runningIds.has(s.id)}
              onClick={() => onSelectSession(s.id)}
              title={new Date(s.created_at).toLocaleString()}
            >
              {t('sessions.looptagAgent', { name: s.looptag_name })}
            </SessionTab>
          ))}
        </div>
      )}

      {showRecord && (
        <LooptagRecord
          taskId={taskId}
          onOpenSession={onSelectSession}
          sessionIds={new Set(agents.map((s) => s.id))}
        />
      )}
    </div>
  );
}

function LooptagChip({
  looptag,
  index,
  count,
  onMove,
  onDetach,
}: {
  looptag: AttachedLooptag;
  index: number;
  count: number;
  onMove: (position: number) => void;
  onDetach: () => void;
}) {
  const { t } = useTranslation('looptags');
  const problem =
    looptag.definition?.error ??
    (looptag.model_problem
      ? describeModelProblem(looptag.model_problem)
      : null);
  const max = looptag.max_firings;
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1 rounded-full border px-2 py-0.5',
        'border-violet-300 bg-violet-50 text-violet-900',
        'dark:border-violet-700 dark:bg-violet-950 dark:text-violet-100',
        problem && 'border-amber-400'
      )}
      title={[
        looptag.definition?.description,
        looptag.definition && scopeLabel(looptag.definition.scope),
        max !== null
          ? t('bar.firings', { firings: looptag.firings, max })
          : null,
        problem,
      ]
        .filter(Boolean)
        .join('\n')}
    >
      <span className="text-xs text-violet-500">{index + 1}</span>
      <span className="font-medium">{looptag.name}</span>
      {looptag.running_session_id && (
        <span
          className="h-2 w-2 rounded-full bg-violet-500 animate-pulse"
          aria-label={t('bar.running')}
        />
      )}
      {problem && (
        <AlertTriangle
          className="h-3.5 w-3.5 text-amber-500"
          aria-label={problem}
        />
      )}
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button
            type="button"
            className="opacity-60 hover:opacity-100"
            aria-label={looptag.name}
          >
            <MoreHorizontal className="h-3.5 w-3.5" />
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start">
          <DropdownMenuItem
            disabled={index === 0}
            onSelect={() => onMove(index - 1)}
          >
            <ChevronLeft className="h-4 w-4 mr-2" />
            {t('bar.moveLeft')}
          </DropdownMenuItem>
          <DropdownMenuItem
            disabled={index === count - 1}
            onSelect={() => onMove(index + 1)}
          >
            <ChevronRight className="h-4 w-4 mr-2" />
            {t('bar.moveRight')}
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem onSelect={onDetach}>
            <X className="h-4 w-4 mr-2" />
            {t('bar.detach')}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </span>
  );
}

function SessionTab({
  selected,
  looptag = false,
  running = false,
  onClick,
  title,
  children,
}: {
  selected: boolean;
  looptag?: boolean;
  running?: boolean;
  onClick: () => void;
  title?: string;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      role="tab"
      aria-selected={selected}
      title={title}
      onClick={onClick}
      className={cn(
        'rounded-md px-2 py-0.5 text-xs border inline-flex items-center gap-1',
        selected
          ? looptag
            ? 'bg-violet-600 text-white border-violet-600'
            : 'bg-foreground text-background border-foreground'
          : looptag
            ? 'border-violet-300 text-violet-800 dark:text-violet-200 hover:bg-violet-50 dark:hover:bg-violet-950'
            : 'hover:bg-muted'
      )}
    >
      {running && (
        <span className="h-1.5 w-1.5 rounded-full bg-current animate-pulse" />
      )}
      {children}
    </button>
  );
}
