import type { TaskStatus } from 'shared/types';
import type { LayoutMode } from '@/components/layout/TasksLayout';

export type { LayoutMode };

/** Board columns, left to right. */
export const TASK_STATUSES: readonly TaskStatus[] = [
  'todo',
  'inprogress',
  'inreview',
  'done',
  'cancelled',
] as const;

/** The `?view=` search param as a mode; anything unknown means none. */
export function parseLayoutMode(view: string | null): LayoutMode {
  return view === 'preview' || view === 'diffs' ? view : null;
}

const MODE_ORDER: LayoutMode[] = [null, 'preview', 'diffs'];

/** The next mode in the keyboard cycle: conversation → preview → diffs → … */
export function cycleLayoutMode(
  mode: LayoutMode,
  direction: 'forward' | 'backward'
): LayoutMode {
  const idx = MODE_ORDER.indexOf(mode);
  const step = direction === 'forward' ? 1 : -1;
  return MODE_ORDER[(idx + step + MODE_ORDER.length) % MODE_ORDER.length];
}

/** Newest attempt by creation time; ties broken by id so the pick is stable. */
export function latestAttemptId(
  attempts: readonly { id: string; created_at: string }[]
): string | undefined {
  if (!attempts.length) return undefined;
  return [...attempts].sort((a, b) => {
    const diff =
      new Date(b.created_at).getTime() - new Date(a.created_at).getTime();
    if (diff !== 0) return diff;
    return a.id.localeCompare(b.id);
  })[0].id;
}

export type BoardMove = 'up' | 'down' | 'left' | 'right';

/**
 * The task the arrow keys select next on the board.
 *
 * With nothing selected, any arrow picks the first task of the first
 * non-empty column. Up/down move within the selected task's column and stop
 * at its ends; left/right jump to the first task of the nearest non-empty
 * column in that direction. Returns null when there is nowhere to go.
 */
export function taskToSelect<T extends { id: string; status: string }>(
  selected: T | null,
  columns: Record<TaskStatus, readonly T[]>,
  move: BoardMove
): T | null {
  const firstOfFirstColumn = () => {
    for (const status of TASK_STATUSES) {
      const tasks = columns[status];
      if (tasks && tasks.length > 0) return tasks[0];
    }
    return null;
  };
  if (!selected) return firstOfFirstColumn();

  const status = selected.status.toLowerCase() as TaskStatus;
  if (move === 'up' || move === 'down') {
    const column = columns[status] || [];
    const idx = column.findIndex((t) => t.id === selected.id);
    if (idx < 0) return null;
    const next = move === 'down' ? idx + 1 : idx - 1;
    return next >= 0 && next < column.length ? column[next] : null;
  }

  const colIdx = TASK_STATUSES.indexOf(status);
  const step = move === 'right' ? 1 : -1;
  for (let i = colIdx + step; i >= 0 && i < TASK_STATUSES.length; i += step) {
    const tasks = columns[TASK_STATUSES[i]];
    if (tasks && tasks.length > 0) return tasks[0];
  }
  return null;
}

/** Shorten a title for the breadcrumb, at a word boundary where possible. */
export function truncateTitle(title: string | undefined, maxLength = 20) {
  if (!title) return 'Task';
  if (title.length <= maxLength) return title;

  const truncated = title.substring(0, maxLength);
  const lastSpace = truncated.lastIndexOf(' ');

  return lastSpace > 0
    ? `${truncated.substring(0, lastSpace)}...`
    : `${truncated}...`;
}
