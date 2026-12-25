import type {
  ReorderTask,
  TaskStatus,
  TaskWithAttemptStatus,
} from 'shared/types';

type Task = TaskWithAttemptStatus;

export type KanbanColumns = Record<TaskStatus, Task[]>;

export const TASK_STATUSES: TaskStatus[] = [
  'todo',
  'inprogress',
  'inreview',
  'done',
  'cancelled',
];

/**
 * Which tab the phone task list prefers to open on, most pressing first: work
 * waiting on the user, then work under way, then the backlog.
 */
export const PHONE_TAB_PRIORITY: TaskStatus[] = [
  'inreview',
  'inprogress',
  'todo',
  'done',
  'cancelled',
];

/** Statuses a task in `current` can be moved to, in board order. */
export const moveTargetsFor = (current: string): TaskStatus[] =>
  TASK_STATUSES.filter((status) => status !== current.toLowerCase());

/** Where a task lands when moved to another column: at its top. */
export const placementAtTopOf = (status: TaskStatus): ReorderTask => ({
  status,
  above_task_id: null,
  below_task_id: null,
});

/**
 * The tab the phone task list opens on: the remembered one if it is a real
 * status, otherwise the first in `PHONE_TAB_PRIORITY` that has tasks.
 */
export function initialPhoneTab(
  columns: KanbanColumns,
  remembered?: string | null
): TaskStatus {
  if (remembered && isStatus(remembered)) return remembered;
  return (
    PHONE_TAB_PRIORITY.find((status) => columns[status].length > 0) ??
    PHONE_TAB_PRIORITY[0]
  );
}

const emptyColumns = <T>(): Record<TaskStatus, T[]> => ({
  todo: [],
  inprogress: [],
  inreview: [],
  done: [],
  cancelled: [],
});

/**
 * Board order within a column: by position, then newest first, then by id.
 * Must match the server's ordering in `Task::reorder`, which decides where a
 * dropped card lands relative to cards that share a position.
 */
export function compareBoardOrder(a: Task, b: Task): number {
  if (a.position !== b.position) return a.position - b.position;
  const age =
    new Date(b.created_at).getTime() - new Date(a.created_at).getTime();
  if (age !== 0) return age;
  return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

const matchesSearch = (task: Task, search: string) => {
  if (!search) return true;
  return (
    task.title.toLowerCase().includes(search) ||
    (task.description?.toLowerCase().includes(search) ?? false)
  );
};

/**
 * Group tasks into one column per status in board order, keeping only those
 * whose title or description contains `searchQuery` (case-insensitive).
 */
export function buildKanbanColumns(
  tasks: Task[],
  searchQuery: string
): KanbanColumns {
  const search = searchQuery.trim().toLowerCase();
  const columns = emptyColumns<Task>();

  for (const task of tasks) {
    if (!matchesSearch(task, search)) continue;
    columns[task.status.toLowerCase() as TaskStatus].push(task);
  }

  for (const column of Object.values(columns)) {
    column.sort(compareBoardOrder);
  }

  return columns;
}

/** Task ids per column, in the order shown. */
export type ColumnOrder = Record<TaskStatus, string[]>;

export const columnOrderOf = (columns: KanbanColumns): ColumnOrder =>
  Object.fromEntries(
    TASK_STATUSES.map((status) => [status, columns[status].map((t) => t.id)])
  ) as ColumnOrder;

const isStatus = (id: string): id is TaskStatus =>
  (TASK_STATUSES as string[]).includes(id);

/** The column holding `id`, which may be a task or a column itself. */
export function findColumn(
  order: ColumnOrder,
  id: string
): TaskStatus | undefined {
  if (isStatus(id)) return id;
  return TASK_STATUSES.find((status) => order[status].includes(id));
}

/**
 * Move `activeId` into the column holding `overId`, while the drag is still
 * in progress, so that column opens a gap for it. Over a card, it goes just
 * above or below that card; over the column itself, it goes to the end.
 * Moves within a column are left to the sortable animation.
 */
export function moveAcrossColumns(
  order: ColumnOrder,
  activeId: string,
  overId: string,
  placeBelowOver: boolean
): ColumnOrder {
  const from = findColumn(order, activeId);
  const to = findColumn(order, overId);
  if (!from || !to || from === to) return order;

  const target = order[to];
  const overIndex = target.indexOf(overId);
  const index =
    overIndex < 0 ? target.length : overIndex + (placeBelowOver ? 1 : 0);

  return {
    ...order,
    [from]: order[from].filter((id) => id !== activeId),
    [to]: [...target.slice(0, index), activeId, ...target.slice(index)],
  };
}

/**
 * Finish a drop within one column: the active card takes the place of the
 * card it was dropped on, or the end of the column if dropped on empty space.
 */
export function moveWithinColumn(
  order: ColumnOrder,
  activeId: string,
  overId: string
): ColumnOrder {
  const column = findColumn(order, activeId);
  if (!column || findColumn(order, overId) !== column) return order;

  const ids = order[column];
  const from = ids.indexOf(activeId);
  const to = isStatus(overId) ? ids.length - 1 : ids.indexOf(overId);
  if (from === to) return order;

  const moved = ids.filter((id) => id !== activeId);
  moved.splice(to, 0, activeId);
  return { ...order, [column]: moved };
}

/** Where `id` sits in `order`, as a reorder request. */
export function placementIn(
  order: ColumnOrder,
  id: string
): ReorderTask | null {
  const status = findColumn(order, id);
  if (!status) return null;
  const ids = order[status];
  const index = ids.indexOf(id);
  return {
    status,
    above_task_id: ids[index - 1] ?? null,
    below_task_id: ids[index + 1] ?? null,
  };
}

export const samePlacement = (a: ReorderTask | null, b: ReorderTask | null) =>
  a?.status === b?.status &&
  a?.above_task_id === b?.above_task_id &&
  a?.below_task_id === b?.below_task_id;

/** A drop the server hasn't confirmed yet. */
export type PendingMove = { taskId: string; placement: ReorderTask };

/**
 * Show unconfirmed drops on top of the latest columns. They are applied one
 * after another, oldest first, as the server will apply them, and each task
 * is placed as the server will place it: directly below its upper neighbour
 * if that's shown, else directly above its lower one, else at the top.
 */
export function applyPendingMoves(
  columns: KanbanColumns,
  moves: PendingMove[]
): KanbanColumns {
  if (moves.length === 0) return columns;

  const result = Object.fromEntries(
    TASK_STATUSES.map((status) => [status, [...columns[status]]])
  ) as KanbanColumns;

  for (const { taskId, placement } of moves) {
    const from = TASK_STATUSES.find((status) =>
      result[status].some((t) => t.id === taskId)
    );
    // Hidden by the search filter, or deleted meanwhile.
    if (!from) continue;
    const task = result[from].find((t) => t.id === taskId)!;
    result[from] = result[from].filter((t) => t.id !== taskId);

    const { status, above_task_id, below_task_id } = placement;
    const target = result[status];
    const above = target.findIndex((t) => t.id === above_task_id);
    const below = target.findIndex((t) => t.id === below_task_id);
    const index = above >= 0 ? above + 1 : below >= 0 ? below : 0;
    target.splice(index, 0, { ...task, status });
  }

  return result;
}
