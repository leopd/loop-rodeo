import { memo, useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Plus } from 'lucide-react';
import type { TaskStatus, TaskWithAttemptStatus } from 'shared/types';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import {
  initialPhoneTab,
  type KanbanColumns,
  TASK_STATUSES,
} from '@/utils/kanbanBoard';
import { readPhoneBoardTab, writePhoneBoardTab } from '@/utils/phoneBoardTab';
import { statusBoardColors, statusLabels } from '@/utils/statusLabels';
import { TaskCardBody } from './TaskCardBody';

type Task = TaskWithAttemptStatus;

interface TaskStatusListProps {
  columns: KanbanColumns;
  onViewTaskDetails: (task: Task) => void;
  onCreateTask?: () => void;
  projectId: string;
}

const tabId = (status: TaskStatus) => `task-status-tab-${status}`;
const PANEL_ID = 'task-status-panel';

/**
 * The board on a phone: one status at a time, picked with tabs, instead of
 * five columns scrolling sideways. There is no dragging here — it would fight
 * with scrolling — so tasks change status from their menu's "Move to".
 */
function TaskStatusList({
  columns,
  onViewTaskDetails,
  onCreateTask,
  projectId,
}: TaskStatusListProps) {
  const { t } = useTranslation('tasks');
  const [active, setActive] = useState<TaskStatus>(() =>
    initialPhoneTab(columns, readPhoneBoardTab(projectId))
  );

  const selectTab = useCallback(
    (status: TaskStatus) => {
      setActive(status);
      writePhoneBoardTab(projectId, status);
    },
    [projectId]
  );

  // The tab strip is wider than the screen; keep the open tab in view.
  const activeTabRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    activeTabRef.current?.scrollIntoView?.({
      block: 'nearest',
      inline: 'nearest',
    });
  }, [active]);

  const handleTabKeyDown = (e: React.KeyboardEvent) => {
    const step = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0;
    if (step === 0) return;
    e.preventDefault();
    const count = TASK_STATUSES.length;
    const index = TASK_STATUSES.indexOf(active);
    selectTab(TASK_STATUSES[(index + step + count) % count]);
  };

  const tasks = columns[active];

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div
        role="tablist"
        aria-label={t('phoneBoard.tabsLabel')}
        className="flex shrink-0 overflow-x-auto border-b bg-background"
        onKeyDown={handleTabKeyDown}
      >
        {TASK_STATUSES.map((status) => {
          const selected = status === active;
          return (
            <button
              key={status}
              ref={selected ? activeTabRef : undefined}
              type="button"
              role="tab"
              id={tabId(status)}
              aria-selected={selected}
              aria-controls={PANEL_ID}
              tabIndex={selected ? 0 : -1}
              onClick={() => selectTab(status)}
              className={cn(
                'flex h-11 shrink-0 items-center gap-2 whitespace-nowrap border-b-2 px-3 text-sm',
                selected
                  ? 'border-foreground text-foreground'
                  : 'border-transparent text-secondary-foreground'
              )}
            >
              <span
                aria-hidden
                className="h-2 w-2 rounded-full"
                style={{
                  backgroundColor: `hsl(var(${statusBoardColors[status]}))`,
                }}
              />
              {statusLabels[status]}
              <span className="text-xs tabular-nums">
                {columns[status].length}
              </span>
            </button>
          );
        })}
      </div>

      <div
        role="tabpanel"
        id={PANEL_ID}
        aria-labelledby={tabId(active)}
        className="min-h-0 flex-1 overflow-y-auto"
      >
        {tasks.length === 0 ? (
          <div className="flex flex-col items-center gap-4 px-4 py-10 text-secondary-foreground">
            <p>{t('phoneBoard.empty')}</p>
            {onCreateTask && (
              <Button variant="outline" onClick={onCreateTask}>
                <Plus className="mr-2 h-4 w-4" />
                {t('phoneBoard.newTask')}
              </Button>
            )}
          </div>
        ) : (
          <ul>
            {tasks.map((task) => (
              <li key={task.id}>
                <div
                  role="button"
                  tabIndex={0}
                  onClick={() => onViewTaskDetails(task)}
                  onKeyDown={(e) => {
                    if (e.target !== e.currentTarget) return;
                    if (e.key === 'Enter' || e.key === ' ') {
                      e.preventDefault();
                      onViewTaskDetails(task);
                    }
                  }}
                  className="cursor-pointer border-b bg-card p-3 text-card-foreground active:bg-accent"
                >
                  <TaskCardBody task={task} projectId={projectId} />
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>
    </div>
  );
}

export default memo(TaskStatusList);
