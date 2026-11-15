import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { makeTask } from '@/test/fixtures';
import {
  beginDrag,
  drag,
  emptySpaceIn,
  installFakeLayout,
  layoutKanban,
  offBoard,
  settleDrags,
  slotIn,
} from '@/test/dnd';
import type { ReorderTask, Task, TaskWithAttemptStatus } from 'shared/types';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock('@/components/ui/actions-dropdown', () => ({
  ActionsDropdown: () => null,
}));

vi.mock('@/hooks', () => ({ useNavigateWithSearch: () => vi.fn() }));
vi.mock('@/lib/api', () => ({ attemptsApi: { get: vi.fn() } }));

import TaskKanbanBoard, { type KanbanColumns } from './TaskKanbanBoard';

const emptyColumns = (): KanbanColumns => ({
  todo: [],
  inprogress: [],
  inreview: [],
  done: [],
  cancelled: [],
});

/** A reorder call whose result the test settles when it chooses. */
type Call = {
  taskId: string;
  placement: ReorderTask;
  resolve: (task: Task) => void;
  reject: (err: Error) => void;
};

const renderBoard = (
  columns: Partial<KanbanColumns>,
  props: { selectedTaskId?: string } = {}
) => {
  const calls: Call[] = [];
  const handlers = {
    onReorder: vi.fn(
      (taskId: string, placement: ReorderTask) =>
        new Promise<Task>((resolve, reject) =>
          calls.push({ taskId, placement, resolve, reject })
        )
    ),
    onViewTaskDetails: vi.fn(),
    onCreateTask: vi.fn(),
  };
  const ui = (cols: Partial<KanbanColumns>) => (
    <TaskKanbanBoard
      columns={{ ...emptyColumns(), ...cols }}
      projectId="project-1"
      selectedTaskId={props.selectedTaskId}
      {...handlers}
    />
  );
  const { container, rerender } = render(ui(columns));
  layoutKanban(container);
  return {
    ...handlers,
    calls,
    container,
    /** Deliver new board data, as the task stream would. */
    update: (cols: Partial<KanbanColumns>) => rerender(ui(cols)),
  };
};

const titlesIn = (container: Element, column: number) =>
  Array.from(
    container.firstElementChild!.children[column].querySelectorAll('h4')
  ).map((h) => h.textContent);

const card = (title: string) =>
  screen.getByText(title).closest('[aria-roledescription]')!;

const task = (
  id: string,
  status: TaskWithAttemptStatus['status'] = 'todo',
  position = 0
) => makeTask({ id, title: id, status, position });

/** A column of tasks with ascending positions, in the order given. */
const column = (
  status: TaskWithAttemptStatus['status'],
  ...ids: string[]
): TaskWithAttemptStatus[] => ids.map((id, i) => task(id, status, i));

const placement = (
  status: ReorderTask['status'],
  above: string | null,
  below: string | null
): ReorderTask => ({ status, above_task_id: above, below_task_id: below });

beforeEach(() => {
  installFakeLayout();
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(async () => {
  cleanup();
  await settleDrags();
});

describe('TaskKanbanBoard', () => {
  it('shows one column per status, in workflow order', () => {
    renderBoard({});

    const headings = ['To Do', 'In Progress', 'In Review', 'Done', 'Cancelled'];
    const rendered = Array.from(document.querySelectorAll('p')).map(
      (p) => p.textContent
    );
    expect(rendered).toEqual(headings);
  });

  it('places each task in the column it was given in', () => {
    const { container } = renderBoard({
      todo: [task('a')],
      inreview: [task('b', 'inreview')],
    });

    expect(titlesIn(container, 0)).toEqual(['a']);
    expect(titlesIn(container, 1)).toEqual([]);
    expect(titlesIn(container, 2)).toEqual(['b']);
  });

  it('keeps the order it was given within a column', () => {
    // Ordering is the caller's responsibility; the board must not resort.
    const { container } = renderBoard({
      todo: [task('c'), task('a'), task('b')],
    });

    expect(titlesIn(container, 0)).toEqual(['c', 'a', 'b']);
  });

  it('opens a task when its card is clicked', () => {
    const a = task('a');
    const { onViewTaskDetails } = renderBoard({ todo: [a] });

    fireEvent.click(card('a'));

    expect(onViewTaskDetails).toHaveBeenCalledWith(a);
  });

  it('highlights only the selected task', () => {
    renderBoard({ todo: [task('a'), task('b')] }, { selectedTaskId: 'b' });

    expect(card('a').className).not.toContain('ring-2');
    expect(card('b').className).toContain('ring-2');
  });

  it('offers task creation from every column header', () => {
    const { onCreateTask } = renderBoard({});

    const buttons = screen.getAllByRole('button', { name: 'actions.addTask' });
    expect(buttons).toHaveLength(5);
    fireEvent.click(buttons[3]);
    expect(onCreateTask).toHaveBeenCalledTimes(1);
  });
});

describe('TaskKanbanBoard reordering within a column', () => {
  const todo = column('todo', 'a', 'b', 'c');

  it('moves a card down onto a later slot', () => {
    const { onReorder, container } = renderBoard({ todo });

    drag(card('a'), slotIn(0, 2));

    expect(onReorder).toHaveBeenCalledWith('a', placement('todo', 'c', null));
    expect(titlesIn(container, 0)).toEqual(['b', 'c', 'a']);
  });

  it('moves a card up to the top', () => {
    const { onReorder, container } = renderBoard({ todo });

    drag(card('c'), slotIn(0, 0));

    expect(onReorder).toHaveBeenCalledWith('c', placement('todo', null, 'a'));
    expect(titlesIn(container, 0)).toEqual(['c', 'a', 'b']);
  });

  it('moves a card between two others', () => {
    const { onReorder, container } = renderBoard({
      todo: column('todo', 'a', 'b', 'c', 'd'),
    });

    drag(card('a'), slotIn(0, 2));

    expect(onReorder).toHaveBeenCalledWith('a', placement('todo', 'c', 'd'));
    expect(titlesIn(container, 0)).toEqual(['b', 'c', 'a', 'd']);
  });

  it('moves a card to the bottom when dropped below every card', () => {
    const { onReorder } = renderBoard({ todo });

    drag(card('a'), emptySpaceIn(0));

    expect(onReorder).toHaveBeenCalledWith('a', placement('todo', 'c', null));
  });

  it('does nothing when dropped back where it started', () => {
    const { onReorder, container } = renderBoard({ todo });

    drag(card('b'), slotIn(0, 1));

    expect(onReorder).not.toHaveBeenCalled();
    expect(titlesIn(container, 0)).toEqual(['a', 'b', 'c']);
  });

  it('does nothing when dropped off the board', () => {
    const { onReorder, container } = renderBoard({ todo });

    drag(card('a'), offBoard(5));

    expect(onReorder).not.toHaveBeenCalled();
    expect(titlesIn(container, 0)).toEqual(['a', 'b', 'c']);
  });

  it('names the neighbours it was shown between when others are hidden', () => {
    // A search filter has hidden 'b' (between 'a' and 'c'); the server places
    // the card relative to the cards the user could see.
    const { onReorder } = renderBoard({ todo: column('todo', 'a', 'c', 'd') });

    drag(card('d'), slotIn(0, 1));

    expect(onReorder).toHaveBeenCalledWith('d', placement('todo', 'a', 'c'));
  });
});

describe('TaskKanbanBoard moving between columns', () => {
  it('drops a card between two cards in another column', () => {
    const { onReorder, container } = renderBoard({
      todo: column('todo', 'a'),
      inprogress: column('inprogress', 'x', 'y'),
    });

    drag(card('a'), slotIn(1, 1));

    expect(onReorder).toHaveBeenCalledWith(
      'a',
      placement('inprogress', 'x', 'y')
    );
    expect(titlesIn(container, 0)).toEqual([]);
    expect(titlesIn(container, 1)).toEqual(['x', 'a', 'y']);
  });

  it('drops a card at the top of another column', () => {
    const { onReorder } = renderBoard({
      todo: column('todo', 'a'),
      inprogress: column('inprogress', 'x', 'y'),
    });

    drag(card('a'), slotIn(1, 0));

    expect(onReorder).toHaveBeenCalledWith(
      'a',
      placement('inprogress', null, 'x')
    );
  });

  it('drops a card at the bottom of another column', () => {
    const { onReorder } = renderBoard({
      todo: column('todo', 'a'),
      inprogress: column('inprogress', 'x', 'y'),
    });

    drag(card('a'), emptySpaceIn(1));

    expect(onReorder).toHaveBeenCalledWith(
      'a',
      placement('inprogress', 'y', null)
    );
  });

  it('drops a card into an empty column', () => {
    const { onReorder, container } = renderBoard({
      todo: column('todo', 'a', 'b'),
    });

    drag(card('a'), emptySpaceIn(3));

    expect(onReorder).toHaveBeenCalledWith('a', placement('done', null, null));
    expect(titlesIn(container, 0)).toEqual(['b']);
    expect(titlesIn(container, 3)).toEqual(['a']);
  });

  it('opens a gap in the column being dragged over', () => {
    const { container } = renderBoard({
      todo: column('todo', 'a'),
      inprogress: column('inprogress', 'x', 'y'),
    });

    const pointer = beginDrag(card('a'), slotIn(1, 1));

    expect(titlesIn(container, 0)).toEqual([]);
    expect(titlesIn(container, 1)).toEqual(['x', 'a', 'y']);
    pointer.release();
  });

  it('puts everything back if the drag ends off the board', () => {
    const { onReorder, container } = renderBoard({
      todo: column('todo', 'a'),
      inprogress: column('inprogress', 'x'),
    });

    // Pass over another column on the way, so it opens a gap first.
    const pointer = beginDrag(card('a'), slotIn(1, 0));
    expect(titlesIn(container, 1)).toEqual(['a', 'x']);
    fireEvent.pointerMove(document, { clientX: 2000, clientY: 100 });
    act(() => {});
    pointer.release();

    expect(onReorder).not.toHaveBeenCalled();
    expect(titlesIn(container, 0)).toEqual(['a']);
    expect(titlesIn(container, 1)).toEqual(['x']);
  });

  it('shows the card with its new status straight away', () => {
    renderBoard({ todo: column('todo', 'a') });

    drag(card('a'), emptySpaceIn(3));

    // The card is rendered by the 'done' column, which passes its status.
    expect(
      card('a').closest('[class*="min-h-40"]') ===
        document.querySelectorAll('[class*="min-h-40"]')[3]
    ).toBe(true);
  });
});

describe('TaskKanbanBoard while a move is being saved', () => {
  const todo = column('todo', 'a', 'b', 'c');

  it('keeps the card where it was dropped until the board data catches up', async () => {
    const { calls, container, update } = renderBoard({ todo });

    drag(card('a'), slotIn(0, 2));
    // The server answers before the stream delivers the change.
    await act(async () => calls[0].resolve({ ...todo[0], position: 3 }));
    expect(titlesIn(container, 0)).toEqual(['b', 'c', 'a']);

    // Unrelated stream update that still has the old position.
    update({ todo: [...todo, task('d', 'todo', 4)] });
    expect(titlesIn(container, 0)).toEqual(['b', 'c', 'a', 'd']);
  });

  it('follows the board data once it shows the saved position', async () => {
    const { calls, container, update } = renderBoard({ todo });

    drag(card('a'), slotIn(0, 2));
    await act(async () => calls[0].resolve({ ...todo[0], position: 3 }));
    update({ todo: [todo[1], todo[2], { ...todo[0], position: 3 }] });
    expect(titlesIn(container, 0)).toEqual(['b', 'c', 'a']);

    // From now on the board data alone decides where the card goes.
    update({ todo: [{ ...todo[0], position: -1 }, todo[1], todo[2]] });
    expect(titlesIn(container, 0)).toEqual(['a', 'b', 'c']);
  });

  it('follows the board data that arrived before the server answered', async () => {
    const { calls, container, update } = renderBoard({ todo });

    drag(card('a'), slotIn(0, 2));
    update({ todo: [todo[1], todo[2], { ...todo[0], position: 3 }] });
    await act(async () => calls[0].resolve({ ...todo[0], position: 3 }));

    update({ todo: [{ ...todo[0], position: -1 }, todo[1], todo[2]] });
    expect(titlesIn(container, 0)).toEqual(['a', 'b', 'c']);
  });

  it('puts the card back if saving fails', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { calls, container } = renderBoard({ todo });

    drag(card('a'), slotIn(0, 2));
    expect(titlesIn(container, 0)).toEqual(['b', 'c', 'a']);
    await act(async () => calls[0].reject(new Error('offline')));

    expect(titlesIn(container, 0)).toEqual(['a', 'b', 'c']);
  });

  it('keeps a newer drop of the same card when an older one fails', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { calls, container } = renderBoard({ todo });

    drag(card('a'), slotIn(0, 2));
    await settleDrags();
    drag(card('a'), slotIn(0, 1));
    expect(titlesIn(container, 0)).toEqual(['b', 'a', 'c']);

    await act(async () => calls[0].reject(new Error('stale')));

    expect(titlesIn(container, 0)).toEqual(['b', 'a', 'c']);
  });

  it('can drag another card while the first is still saving', async () => {
    const { calls, container } = renderBoard({ todo });

    drag(card('a'), slotIn(0, 2));
    await settleDrags();
    drag(card('c'), slotIn(0, 0));

    expect(calls.map((c) => c.taskId)).toEqual(['a', 'c']);
    expect(calls[1].placement).toEqual(placement('todo', null, 'b'));
    expect(titlesIn(container, 0)).toEqual(['c', 'b', 'a']);
  });
});
