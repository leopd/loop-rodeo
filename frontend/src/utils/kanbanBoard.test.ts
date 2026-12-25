import { describe, expect, it } from 'vitest';

import { makeTask } from '@/test/fixtures';
import type { TaskWithAttemptStatus } from 'shared/types';

import {
  applyPendingMoves,
  buildKanbanColumns,
  type ColumnOrder,
  columnOrderOf,
  compareBoardOrder,
  findColumn,
  initialPhoneTab,
  moveAcrossColumns,
  moveTargetsFor,
  moveWithinColumn,
  PHONE_TAB_PRIORITY,
  placementAtTopOf,
  placementIn,
  samePlacement,
  TASK_STATUSES,
} from './kanbanBoard';

const ids = (tasks: TaskWithAttemptStatus[]) => tasks.map((t) => t.id);

describe('buildKanbanColumns', () => {
  it('has an empty column for every status when there are no tasks', () => {
    expect(buildKanbanColumns([], '')).toEqual({
      todo: [],
      inprogress: [],
      inreview: [],
      done: [],
      cancelled: [],
    });
  });

  it('puts each task in the column for its status', () => {
    const columns = buildKanbanColumns(
      [
        makeTask({ id: 'a', status: 'todo' }),
        makeTask({ id: 'b', status: 'inreview' }),
        makeTask({ id: 'c', status: 'cancelled' }),
      ],
      ''
    );

    expect(ids(columns.todo)).toEqual(['a']);
    expect(ids(columns.inreview)).toEqual(['b']);
    expect(ids(columns.cancelled)).toEqual(['c']);
    expect(columns.done).toEqual([]);
  });

  it('orders each column by position, whatever order tasks arrive in', () => {
    const columns = buildKanbanColumns(
      [
        makeTask({ id: 'mid', position: 1 }),
        makeTask({ id: 'bottom', position: 2.5 }),
        makeTask({ id: 'top', position: -3 }),
      ],
      ''
    );

    expect(ids(columns.todo)).toEqual(['top', 'mid', 'bottom']);
  });

  it('does not reorder the array it was given', () => {
    const tasks = [
      makeTask({ id: 'low', position: 1 }),
      makeTask({ id: 'high', position: 0 }),
    ];

    buildKanbanColumns(tasks, '');

    expect(ids(tasks)).toEqual(['low', 'high']);
  });

  describe('search', () => {
    const tasks = [
      makeTask({ id: 'a', title: 'Fix Login bug', description: null }),
      makeTask({ id: 'b', title: 'Refactor', description: 'touches LOGIN' }),
      makeTask({ id: 'c', title: 'Docs', description: 'unrelated' }),
    ];

    it('keeps tasks whose title or description match, ignoring case', () => {
      expect(ids(buildKanbanColumns(tasks, 'login').todo).sort()).toEqual([
        'a',
        'b',
      ]);
    });

    it('ignores surrounding whitespace in the query', () => {
      expect(ids(buildKanbanColumns(tasks, '  DOCS ').todo)).toEqual(['c']);
    });

    it('treats a blank query as no filter', () => {
      expect(buildKanbanColumns(tasks, '   ').todo).toHaveLength(3);
    });

    it('can empty every column', () => {
      const columns = buildKanbanColumns(tasks, 'nothing matches this');
      expect(Object.values(columns).flat()).toEqual([]);
    });
  });
});

describe('compareBoardOrder', () => {
  const sorted = (...tasks: TaskWithAttemptStatus[]) =>
    ids([...tasks].sort(compareBoardOrder));

  it('puts lower positions first', () => {
    expect(
      sorted(
        makeTask({ id: 'b', position: 2 }),
        makeTask({ id: 'a', position: 1 })
      )
    ).toEqual(['a', 'b']);
  });

  it('breaks position ties newest first', () => {
    expect(
      sorted(
        makeTask({ id: 'old', created_at: '2026-01-01T00:00:00.000Z' }),
        makeTask({ id: 'new', created_at: '2026-01-01T00:00:00.001Z' })
      )
    ).toEqual(['new', 'old']);
  });

  it('breaks remaining ties by id, as the server does', () => {
    // UUIDs as text sort the same way as the server's UUID bytes.
    expect(
      sorted(
        makeTask({ id: 'b0000000-0000-0000-0000-000000000000' }),
        makeTask({ id: 'a0000000-0000-0000-0000-000000000000' })
      )
    ).toEqual([
      'a0000000-0000-0000-0000-000000000000',
      'b0000000-0000-0000-0000-000000000000',
    ]);
  });
});

const order = (columns: Partial<ColumnOrder>): ColumnOrder => ({
  todo: [],
  inprogress: [],
  inreview: [],
  done: [],
  cancelled: [],
  ...columns,
});

describe('columnOrderOf', () => {
  it('lists the ids in each column in order', () => {
    const columns = buildKanbanColumns(
      [
        makeTask({ id: 'a', position: 1 }),
        makeTask({ id: 'b', position: 0 }),
        makeTask({ id: 'c', status: 'done' }),
      ],
      ''
    );

    expect(columnOrderOf(columns)).toEqual(
      order({ todo: ['b', 'a'], done: ['c'] })
    );
  });
});

describe('findColumn', () => {
  const board = order({ todo: ['a'], done: ['b'] });

  it('finds the column holding a task', () => {
    expect(findColumn(board, 'b')).toBe('done');
  });

  it('treats a column id as itself', () => {
    expect(findColumn(board, 'inreview')).toBe('inreview');
  });

  it('knows nothing of an unknown id', () => {
    expect(findColumn(board, 'zzz')).toBeUndefined();
  });
});

describe('moveAcrossColumns', () => {
  const board = order({ todo: ['a', 'b'], done: ['x', 'y'] });

  it('opens a gap above the card it is over', () => {
    expect(moveAcrossColumns(board, 'a', 'y', false)).toEqual(
      order({ todo: ['b'], done: ['x', 'a', 'y'] })
    );
  });

  it('opens a gap below the card it is over', () => {
    expect(moveAcrossColumns(board, 'a', 'x', true)).toEqual(
      order({ todo: ['b'], done: ['x', 'a', 'y'] })
    );
  });

  it('goes to the end when over the column itself', () => {
    expect(moveAcrossColumns(board, 'a', 'done', false)).toEqual(
      order({ todo: ['b'], done: ['x', 'y', 'a'] })
    );
  });

  it('moves into an empty column', () => {
    expect(moveAcrossColumns(board, 'a', 'inreview', false)).toEqual(
      order({ todo: ['b'], inreview: ['a'], done: ['x', 'y'] })
    );
  });

  it('leaves moves within a column alone', () => {
    expect(moveAcrossColumns(board, 'a', 'b', true)).toBe(board);
    expect(moveAcrossColumns(board, 'a', 'todo', false)).toBe(board);
  });

  it('ignores unknown ids', () => {
    expect(moveAcrossColumns(board, 'zzz', 'done', false)).toBe(board);
  });
});

describe('moveWithinColumn', () => {
  const board = order({ todo: ['a', 'b', 'c', 'd'], done: ['x'] });

  it('moves a card down to the slot it was dropped on', () => {
    expect(moveWithinColumn(board, 'a', 'c').todo).toEqual([
      'b',
      'c',
      'a',
      'd',
    ]);
  });

  it('moves a card up to the slot it was dropped on', () => {
    expect(moveWithinColumn(board, 'd', 'b').todo).toEqual([
      'a',
      'd',
      'b',
      'c',
    ]);
  });

  it('moves a card to the end when dropped on its column', () => {
    expect(moveWithinColumn(board, 'b', 'todo').todo).toEqual([
      'a',
      'c',
      'd',
      'b',
    ]);
  });

  it('changes nothing when dropped on itself', () => {
    expect(moveWithinColumn(board, 'b', 'b')).toBe(board);
  });

  it('leaves drops on another column alone', () => {
    expect(moveWithinColumn(board, 'a', 'x')).toBe(board);
  });
});

describe('placementIn', () => {
  const board = order({ todo: ['a', 'b', 'c'], done: ['x'] });

  it('names both neighbours of a card in the middle', () => {
    expect(placementIn(board, 'b')).toEqual({
      status: 'todo',
      above_task_id: 'a',
      below_task_id: 'c',
    });
  });

  it('has no upper neighbour at the top, nor lower at the bottom', () => {
    expect(placementIn(board, 'a')?.above_task_id).toBeNull();
    expect(placementIn(board, 'c')?.below_task_id).toBeNull();
  });

  it('has no neighbours alone in a column', () => {
    expect(placementIn(board, 'x')).toEqual({
      status: 'done',
      above_task_id: null,
      below_task_id: null,
    });
  });

  it('is null for a card not on the board', () => {
    expect(placementIn(board, 'zzz')).toBeNull();
  });
});

describe('samePlacement', () => {
  const at = {
    status: 'todo' as const,
    above_task_id: 'a',
    below_task_id: null,
  };

  it('matches identical placements', () => {
    expect(samePlacement(at, { ...at })).toBe(true);
  });

  it('distinguishes any difference', () => {
    expect(samePlacement(at, { ...at, status: 'done' })).toBe(false);
    expect(samePlacement(at, { ...at, above_task_id: 'b' })).toBe(false);
    expect(samePlacement(at, { ...at, below_task_id: 'c' })).toBe(false);
  });
});

describe('applyPendingMoves', () => {
  const columnsOf = (...tasks: TaskWithAttemptStatus[]) =>
    buildKanbanColumns(tasks, '');
  const board = columnsOf(
    makeTask({ id: 'a', position: 0 }),
    makeTask({ id: 'b', position: 1 }),
    makeTask({ id: 'c', position: 2 }),
    makeTask({ id: 'x', status: 'done', position: 0 })
  );
  const move = (
    taskId: string,
    status: TaskWithAttemptStatus['status'],
    above: string | null,
    below: string | null
  ) => ({
    taskId,
    placement: { status, above_task_id: above, below_task_id: below },
  });

  it('returns the columns untouched with nothing pending', () => {
    expect(applyPendingMoves(board, [])).toBe(board);
  });

  it('places a card directly below its upper neighbour', () => {
    const result = applyPendingMoves(board, [move('a', 'todo', 'b', 'c')]);

    expect(ids(result.todo)).toEqual(['b', 'a', 'c']);
  });

  it('moves a card into another column, with that status', () => {
    const result = applyPendingMoves(board, [move('b', 'done', 'x', null)]);

    expect(ids(result.todo)).toEqual(['a', 'c']);
    expect(ids(result.done)).toEqual(['x', 'b']);
    expect(result.done[1].status).toBe('done');
  });

  it('falls back to the lower neighbour when the upper is not shown', () => {
    const result = applyPendingMoves(board, [move('c', 'todo', 'hidden', 'a')]);

    expect(ids(result.todo)).toEqual(['c', 'a', 'b']);
  });

  it('goes to the top when neither neighbour is shown', () => {
    const result = applyPendingMoves(board, [
      move('c', 'done', 'gone', 'gone2'),
    ]);

    expect(ids(result.done)).toEqual(['c', 'x']);
  });

  it('skips a pending card that is no longer shown', () => {
    const result = applyPendingMoves(board, [move('gone', 'todo', null, null)]);

    expect(ids(result.todo)).toEqual(['a', 'b', 'c']);
  });

  it('applies moves in order, each against the result of the last', () => {
    // 'a' went below 'c'; then 'c' went to the top. Applying both against
    // the original columns would lose 'a''s neighbour.
    const result = applyPendingMoves(board, [
      move('a', 'todo', 'c', null),
      move('c', 'todo', null, 'b'),
    ]);

    expect(ids(result.todo)).toEqual(['c', 'b', 'a']);
  });

  it('applies moves across columns', () => {
    const result = applyPendingMoves(board, [
      move('a', 'done', null, 'x'),
      move('c', 'todo', null, 'b'),
    ]);

    expect(ids(result.todo)).toEqual(['c', 'b']);
    expect(ids(result.done)).toEqual(['a', 'x']);
  });

  it('does not modify the columns it was given', () => {
    applyPendingMoves(board, [move('a', 'done', null, null)]);

    expect(ids(board.todo)).toEqual(['a', 'b', 'c']);
    expect(ids(board.done)).toEqual(['x']);
  });
});

describe('moveTargetsFor', () => {
  it('offers every status but the current one, in board order', () => {
    expect(moveTargetsFor('inprogress')).toEqual([
      'todo',
      'inreview',
      'done',
      'cancelled',
    ]);
  });

  it('never offers a move to where the task already is', () => {
    for (const status of TASK_STATUSES) {
      expect(moveTargetsFor(status)).not.toContain(status);
      expect(moveTargetsFor(status)).toHaveLength(TASK_STATUSES.length - 1);
    }
  });

  it('reads the status the way the board does, ignoring case', () => {
    expect(moveTargetsFor('InReview')).not.toContain('inreview');
  });

  it('offers everything for a status it does not know', () => {
    expect(moveTargetsFor('')).toEqual(TASK_STATUSES);
  });
});

describe('placementAtTopOf', () => {
  it('names the column and no neighbours, which the server reads as the top', () => {
    expect(placementAtTopOf('done')).toEqual({
      status: 'done',
      above_task_id: null,
      below_task_id: null,
    });
  });
});

describe('initialPhoneTab', () => {
  const columns = (...tasks: TaskWithAttemptStatus[]) =>
    buildKanbanColumns(tasks, '');

  it('opens on work waiting for review when there is some', () => {
    const board = columns(
      makeTask({ id: 'a', status: 'todo' }),
      makeTask({ id: 'b', status: 'inprogress' }),
      makeTask({ id: 'c', status: 'inreview' })
    );
    expect(initialPhoneTab(board)).toBe('inreview');
  });

  it('falls through to work in progress, then the backlog', () => {
    expect(
      initialPhoneTab(
        columns(
          makeTask({ id: 'a', status: 'todo' }),
          makeTask({ id: 'b', status: 'inprogress' })
        )
      )
    ).toBe('inprogress');
    expect(
      initialPhoneTab(columns(makeTask({ id: 'a', status: 'todo' })))
    ).toBe('todo');
  });

  it('prefers anything live over finished work', () => {
    const board = columns(
      makeTask({ id: 'a', status: 'done' }),
      makeTask({ id: 'b', status: 'cancelled' }),
      makeTask({ id: 'c', status: 'todo' })
    );
    expect(initialPhoneTab(board)).toBe('todo');
  });

  it('reaches finished work when that is all there is', () => {
    expect(
      initialPhoneTab(columns(makeTask({ id: 'a', status: 'cancelled' })))
    ).toBe('cancelled');
  });

  it('opens on the first preference for an empty board', () => {
    expect(initialPhoneTab(columns())).toBe(PHONE_TAB_PRIORITY[0]);
  });

  it('returns to the remembered tab even if it is now empty', () => {
    const board = columns(makeTask({ id: 'a', status: 'inreview' }));
    expect(initialPhoneTab(board, 'done')).toBe('done');
  });

  it('ignores a remembered value that is not a status', () => {
    const board = columns(makeTask({ id: 'a', status: 'inprogress' }));
    expect(initialPhoneTab(board, 'archived')).toBe('inprogress');
    expect(initialPhoneTab(board, '')).toBe('inprogress');
    expect(initialPhoneTab(board, null)).toBe('inprogress');
  });

  it('covers every status exactly once in its preferences', () => {
    expect([...PHONE_TAB_PRIORITY].sort()).toEqual([...TASK_STATUSES].sort());
  });
});
