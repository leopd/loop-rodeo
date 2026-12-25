import { describe, expect, it } from 'vitest';
import type { TaskStatus } from 'shared/types';
import {
  cycleLayoutMode,
  latestAttemptId,
  parseLayoutMode,
  taskToSelect,
  truncateTitle,
} from './taskNavigation';

type T = { id: string; status: string };
const t = (id: string, status: TaskStatus): T => ({ id, status });

function board(cols: Partial<Record<TaskStatus, T[]>>) {
  return {
    todo: [],
    inprogress: [],
    inreview: [],
    done: [],
    cancelled: [],
    ...cols,
  } as Record<TaskStatus, T[]>;
}

describe('parseLayoutMode', () => {
  it('accepts the two aux views and nothing else', () => {
    expect(parseLayoutMode('preview')).toBe('preview');
    expect(parseLayoutMode('diffs')).toBe('diffs');
    expect(parseLayoutMode('logs')).toBeNull();
    expect(parseLayoutMode('')).toBeNull();
    expect(parseLayoutMode(null)).toBeNull();
  });
});

describe('cycleLayoutMode', () => {
  it('goes conversation → preview → diffs → conversation', () => {
    expect(cycleLayoutMode(null, 'forward')).toBe('preview');
    expect(cycleLayoutMode('preview', 'forward')).toBe('diffs');
    expect(cycleLayoutMode('diffs', 'forward')).toBeNull();
  });

  it('runs the other way backwards', () => {
    expect(cycleLayoutMode(null, 'backward')).toBe('diffs');
    expect(cycleLayoutMode('diffs', 'backward')).toBe('preview');
    expect(cycleLayoutMode('preview', 'backward')).toBeNull();
  });
});

describe('latestAttemptId', () => {
  it('is undefined with no attempts', () => {
    expect(latestAttemptId([])).toBeUndefined();
  });

  it('picks the newest regardless of input order', () => {
    expect(
      latestAttemptId([
        { id: 'old', created_at: '2026-01-01T00:00:00Z' },
        { id: 'new', created_at: '2026-03-01T00:00:00Z' },
        { id: 'mid', created_at: '2026-02-01T00:00:00Z' },
      ])
    ).toBe('new');
  });

  it('breaks ties by id so the choice is stable', () => {
    const at = '2026-01-01T00:00:00Z';
    expect(
      latestAttemptId([
        { id: 'b', created_at: at },
        { id: 'a', created_at: at },
      ])
    ).toBe('a');
  });

  it('does not reorder the caller’s array', () => {
    const attempts = [
      { id: 'old', created_at: '2026-01-01T00:00:00Z' },
      { id: 'new', created_at: '2026-03-01T00:00:00Z' },
    ];
    latestAttemptId(attempts);
    expect(attempts.map((a) => a.id)).toEqual(['old', 'new']);
  });
});

describe('taskToSelect', () => {
  const a1 = t('a1', 'todo');
  const a2 = t('a2', 'todo');
  const a3 = t('a3', 'todo');
  const r1 = t('r1', 'inreview');
  const d1 = t('d1', 'done');
  const cols = board({ todo: [a1, a2, a3], inreview: [r1], done: [d1] });

  it('with nothing selected, any arrow picks the first task of the first non-empty column', () => {
    for (const move of ['up', 'down', 'left', 'right'] as const) {
      expect(taskToSelect(null, cols, move)).toBe(a1);
    }
    expect(taskToSelect(null, board({ done: [d1] }), 'down')).toBe(d1);
    expect(taskToSelect(null, board({}), 'down')).toBeNull();
  });

  it('moves up and down within the column and stops at the ends', () => {
    expect(taskToSelect(a1, cols, 'down')).toBe(a2);
    expect(taskToSelect(a2, cols, 'down')).toBe(a3);
    expect(taskToSelect(a3, cols, 'down')).toBeNull();
    expect(taskToSelect(a2, cols, 'up')).toBe(a1);
    expect(taskToSelect(a1, cols, 'up')).toBeNull();
  });

  it('jumps sideways to the first task of the nearest non-empty column', () => {
    // In Progress is empty, so right from To Do lands in In Review.
    expect(taskToSelect(a3, cols, 'right')).toBe(r1);
    expect(taskToSelect(r1, cols, 'right')).toBe(d1);
    expect(taskToSelect(d1, cols, 'right')).toBeNull();
    expect(taskToSelect(d1, cols, 'left')).toBe(r1);
    expect(taskToSelect(r1, cols, 'left')).toBe(a1);
    expect(taskToSelect(a1, cols, 'left')).toBeNull();
  });

  it('does nothing vertically for a selected task hidden by the search filter', () => {
    const hidden = t('hidden', 'todo');
    expect(taskToSelect(hidden, cols, 'down')).toBeNull();
    // Sideways still works: it only needs the column.
    expect(taskToSelect(hidden, cols, 'right')).toBe(r1);
  });

  it('accepts statuses in any case', () => {
    expect(taskToSelect({ id: 'a1', status: 'TODO' }, cols, 'down')).toBe(a2);
  });
});

describe('truncateTitle', () => {
  it('falls back to "Task" without a title', () => {
    expect(truncateTitle(undefined)).toBe('Task');
    expect(truncateTitle('')).toBe('Task');
  });

  it('leaves short titles alone', () => {
    expect(truncateTitle('Fix login')).toBe('Fix login');
    expect(truncateTitle('x'.repeat(20))).toBe('x'.repeat(20));
  });

  it('cuts at the last word boundary within the limit', () => {
    expect(truncateTitle('Add retries to the websocket client')).toBe(
      'Add retries to the...'
    );
  });

  it('cuts mid-word when there is no space to cut at', () => {
    expect(truncateTitle('Supercalifragilisticexpialidocious')).toBe(
      'Supercalifragilistic...'
    );
  });
});
