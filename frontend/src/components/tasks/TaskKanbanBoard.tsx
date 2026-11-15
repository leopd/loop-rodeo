import { memo, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  type DragEndEvent,
  type DragOverEvent,
  type DragStartEvent,
  KanbanBoard,
  KanbanCards,
  KanbanHeader,
  KanbanProvider,
} from '@/components/ui/shadcn-io/kanban';
import { TaskCard } from './TaskCard';
import type {
  ReorderTask,
  Task,
  TaskStatus,
  TaskWithAttemptStatus,
} from 'shared/types';
import { statusBoardColors, statusLabels } from '@/utils/statusLabels';
import {
  applyPendingMoves,
  type ColumnOrder,
  columnOrderOf,
  type KanbanColumns,
  moveAcrossColumns,
  moveWithinColumn,
  placementIn,
  samePlacement,
  TASK_STATUSES,
} from '@/utils/kanbanBoard';

export type { KanbanColumns };

interface TaskKanbanBoardProps {
  columns: KanbanColumns;
  /** Persist a drop. The board shows the move until the result comes back
   * through `columns`, or undoes it if this rejects. */
  onReorder: (taskId: string, placement: ReorderTask) => Promise<Task>;
  onViewTaskDetails: (task: TaskWithAttemptStatus) => void;
  selectedTaskId?: string;
  onCreateTask?: () => void;
  projectId: string;
}

type Pending = {
  placement: ReorderTask;
  /** Distinguishes repeat drops of the same card. */
  drop: number;
  /** Where the server put the card, once it has answered. */
  saved?: Pick<Task, 'status' | 'position'>;
};

type Drag = {
  taskId: string;
  from: ReorderTask | null;
};

function TaskKanbanBoard({
  columns,
  onReorder,
  onViewTaskDetails,
  selectedTaskId,
  onCreateTask,
  projectId,
}: TaskKanbanBoardProps) {
  const [pending, setPending] = useState<Record<string, Pending>>({});
  // The board's order while a drag is in progress, with the dragged card
  // moved into whichever column it is over. Mirrored in a ref because drag
  // events can arrive before React has re-rendered with the latest state.
  const [dragOrder, setDragOrder] = useState<ColumnOrder | null>(null);
  const dragOrderRef = useRef<ColumnOrder | null>(null);
  const dragRef = useRef<Drag | null>(null);
  const dropCount = useRef(0);

  const updateDragOrder = (order: ColumnOrder | null) => {
    dragOrderRef.current = order;
    setDragOrder(order);
  };

  const shown = useMemo(
    () =>
      applyPendingMoves(
        columns,
        Object.entries(pending)
          .sort(([, a], [, b]) => a.drop - b.drop)
          .map(([taskId, p]) => ({ taskId, placement: p.placement }))
      ),
    [columns, pending]
  );

  // Stop overriding a card once the board data shows it where the server
  // put it, or no longer shows it at all.
  useEffect(() => {
    const settled = Object.entries(pending).filter(([id, p]) => {
      if (!p.saved) return false;
      const task = Object.values(columns)
        .flat()
        .find((t) => t.id === id);
      return (
        !task ||
        (task.status === p.saved.status && task.position === p.saved.position)
      );
    });
    if (settled.length === 0) return;
    setPending((current) => {
      const next = { ...current };
      for (const [id, p] of settled) {
        if (next[id]?.drop === p.drop) delete next[id];
      }
      return next;
    });
  }, [columns, pending]);

  const visible = useMemo(() => {
    if (!dragOrder) return shown;
    const byId = new Map(
      Object.values(shown)
        .flat()
        .map((task) => [task.id, task])
    );
    return Object.fromEntries(
      TASK_STATUSES.map((status) => [
        status,
        dragOrder[status].flatMap((id) => {
          const task = byId.get(id);
          return task ? [task] : [];
        }),
      ])
    ) as KanbanColumns;
  }, [shown, dragOrder]);

  const handleDragStart = useCallback(
    ({ active }: DragStartEvent) => {
      const order = columnOrderOf(shown);
      const taskId = active.id as string;
      dragRef.current = { taskId, from: placementIn(order, taskId) };
      updateDragOrder(order);
    },
    [shown]
  );

  const handleDragOver = useCallback(({ active, over }: DragOverEvent) => {
    const order = dragOrderRef.current;
    if (!order || !over) return;
    const dragged = active.rect.current.translated;
    const placeBelowOver =
      !!dragged &&
      dragged.top + dragged.height / 2 > over.rect.top + over.rect.height / 2;
    const next = moveAcrossColumns(
      order,
      active.id as string,
      over.id as string,
      placeBelowOver
    );
    if (next !== order) updateDragOrder(next);
  }, []);

  const handleDragCancel = useCallback(() => {
    dragRef.current = null;
    updateDragOrder(null);
  }, []);

  const handleDragEnd = useCallback(
    ({ over }: DragEndEvent) => {
      const drag = dragRef.current;
      const order = dragOrderRef.current;
      handleDragCancel();
      if (!drag || !order || !over) return;

      const { taskId } = drag;
      const placement = placementIn(
        moveWithinColumn(order, taskId, over.id as string),
        taskId
      );
      if (!placement || samePlacement(placement, drag.from)) return;

      const drop = ++dropCount.current;
      setPending((current) => ({ ...current, [taskId]: { placement, drop } }));

      // Later drops of the same card supersede this one.
      const updateThisDrop = (update: (p: Pending) => Pending | null) =>
        setPending((current) => {
          const p = current[taskId];
          if (p?.drop !== drop) return current;
          const next = { ...current };
          const updated = update(p);
          if (updated) next[taskId] = updated;
          else delete next[taskId];
          return next;
        });

      onReorder(taskId, placement).then(
        (task) =>
          updateThisDrop((p) => ({
            ...p,
            saved: { status: task.status, position: task.position },
          })),
        (err) => {
          console.error('Failed to move task:', err);
          updateThisDrop(() => null);
        }
      );
    },
    [handleDragCancel, onReorder]
  );

  return (
    <KanbanProvider
      onDragStart={handleDragStart}
      onDragOver={handleDragOver}
      onDragEnd={handleDragEnd}
      onDragCancel={handleDragCancel}
    >
      {TASK_STATUSES.map((statusKey: TaskStatus) => {
        const tasks = visible[statusKey];
        return (
          <KanbanBoard key={statusKey} id={statusKey}>
            <KanbanHeader
              name={statusLabels[statusKey]}
              color={statusBoardColors[statusKey]}
              onAddTask={onCreateTask}
            />
            <KanbanCards items={tasks.map((task) => task.id)}>
              {tasks.map((task, index) => (
                <TaskCard
                  key={task.id}
                  task={task}
                  index={index}
                  status={statusKey}
                  onViewDetails={onViewTaskDetails}
                  isOpen={selectedTaskId === task.id}
                  projectId={projectId}
                />
              ))}
            </KanbanCards>
          </KanbanBoard>
        );
      })}
    </KanbanProvider>
  );
}

export default memo(TaskKanbanBoard);
