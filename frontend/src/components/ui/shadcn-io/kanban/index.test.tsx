import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { createRef } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
  drag,
  emptySpaceIn,
  installFakeLayout,
  layoutKanban,
  nudge,
  offBoard,
  settleDrags,
  slotIn,
} from '@/test/dnd';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

import {
  type DragEndEvent,
  KanbanBoard,
  KanbanCard,
  KanbanCards,
  KanbanHeader,
  KanbanProvider,
} from '.';

type Columns = Record<string, string[]>;

const renderBoard = (
  columns: Columns,
  cardProps: (
    id: string
  ) => Partial<Parameters<typeof KanbanCard>[0]> = () => ({})
) => {
  const onDragEnd = vi.fn<(e: DragEndEvent) => void>();
  const { container } = render(
    <KanbanProvider onDragEnd={onDragEnd}>
      {Object.entries(columns).map(([columnId, cardIds]) => (
        <KanbanBoard key={columnId} id={columnId}>
          <KanbanCards items={cardIds}>
            {cardIds.map((id, index) => (
              <KanbanCard
                key={id}
                id={id}
                name={`card ${id}`}
                index={index}
                parent={columnId}
                {...cardProps(id)}
              />
            ))}
          </KanbanCards>
        </KanbanBoard>
      ))}
    </KanbanProvider>
  );
  layoutKanban(container);
  return { onDragEnd };
};

const card = (id: string) =>
  screen.getByText(`card ${id}`).closest('[aria-roledescription]')!;

const dropOf = (onDragEnd: ReturnType<typeof renderBoard>['onDragEnd']) => {
  expect(onDragEnd).toHaveBeenCalledTimes(1);
  const { active, over } = onDragEnd.mock.calls[0][0];
  return { active: active.id, data: active.data.current, over: over?.id };
};

beforeEach(installFakeLayout);
afterEach(async () => {
  cleanup();
  await settleDrags();
});

describe('KanbanProvider drag and drop', () => {
  const board = { todo: ['a', 'b', 'c'], doing: ['d'], done: [] };

  it('reports an empty column a card is dropped onto', () => {
    const { onDragEnd } = renderBoard(board);

    drag(card('a'), emptySpaceIn(2));

    expect(dropOf(onDragEnd)).toMatchObject({ active: 'a', over: 'done' });
  });

  it("carries the card's index and column as drag data", () => {
    const { onDragEnd } = renderBoard(board);

    drag(card('b'), emptySpaceIn(1));

    expect(dropOf(onDragEnd).data).toMatchObject({
      type: 'card',
      index: 1,
      parent: 'todo',
    });
  });

  it('resolves a drop onto a card in another column to that card', () => {
    const { onDragEnd } = renderBoard(board);

    drag(card('a'), slotIn(1, 0));

    expect(dropOf(onDragEnd).over).toBe('d');
  });

  it('resolves a drop onto another card in the same column to that card', () => {
    const { onDragEnd } = renderBoard(board);

    drag(card('a'), slotIn(0, 2));

    expect(dropOf(onDragEnd)).toMatchObject({ active: 'a', over: 'c' });
  });

  it('resolves a drop back onto its own slot to itself', () => {
    const { onDragEnd } = renderBoard(board);

    drag(card('b'), slotIn(0, 1));

    expect(dropOf(onDragEnd)).toMatchObject({ active: 'b', over: 'b' });
  });

  it('resolves a drop below the last card to the last card', () => {
    const { onDragEnd } = renderBoard(board);

    drag(card('a'), emptySpaceIn(0));

    expect(dropOf(onDragEnd).over).toBe('c');
  });

  it("resolves a drop on a column's header to its first card", () => {
    const { onDragEnd } = renderBoard(board);

    drag(card('c'), { x: 100, y: 10 });

    expect(dropOf(onDragEnd).over).toBe('a');
  });

  it('reports no target when dropped outside every column', () => {
    const { onDragEnd } = renderBoard(board);

    drag(card('a'), offBoard(3));

    expect(dropOf(onDragEnd).over).toBeUndefined();
  });

  it('can move a card out of a column that holds only that card', () => {
    const { onDragEnd } = renderBoard(board);

    drag(card('d'), emptySpaceIn(0));

    expect(dropOf(onDragEnd)).toMatchObject({ active: 'd', over: 'c' });
  });

  it('does not start a drag for movement under the activation distance', () => {
    const { onDragEnd } = renderBoard(board);

    nudge(card('a'), 5);

    expect(onDragEnd).not.toHaveBeenCalled();
  });

  it('does not drag a card that has dragging disabled', () => {
    const { onDragEnd } = renderBoard(board, (id) => ({
      dragDisabled: id === 'a',
    }));

    drag(card('a'), emptySpaceIn(2));
    expect(onDragEnd).not.toHaveBeenCalled();

    drag(card('b'), emptySpaceIn(2));
    expect(onDragEnd).toHaveBeenCalledTimes(1);
  });

  it('ignores presses with a button other than the primary one', () => {
    const { onDragEnd } = renderBoard(board);
    const source = card('a');

    fireEvent.pointerDown(source, { clientX: 100, clientY: 70, button: 2 });
    fireEvent.pointerMove(source, { clientX: 500, clientY: 70 });
    fireEvent.pointerUp(source, { clientX: 500, clientY: 70 });

    expect(onDragEnd).not.toHaveBeenCalled();
  });

  it('handles consecutive drags independently', () => {
    const { onDragEnd } = renderBoard(board);

    drag(card('a'), emptySpaceIn(1));
    drag(card('c'), emptySpaceIn(2));

    expect(onDragEnd).toHaveBeenCalledTimes(2);
    expect(onDragEnd.mock.calls[1][0].active.id).toBe('c');
    expect(onDragEnd.mock.calls[1][0].over?.id).toBe('done');
  });

  it('swallows the click that immediately follows a drag', () => {
    // Otherwise releasing a dragged card would also open it.
    const onClick = vi.fn();
    renderBoard(board, () => ({ onClick }));

    drag(card('a'), emptySpaceIn(1));
    fireEvent.click(card('a'));

    expect(onClick).not.toHaveBeenCalled();
  });

  it('accepts clicks again once a drag has settled', async () => {
    const onClick = vi.fn();
    renderBoard(board, () => ({ onClick }));

    drag(card('a'), emptySpaceIn(1));
    await settleDrags();
    fireEvent.click(card('a'));

    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it('still allows a click after a press too small to drag', () => {
    const onClick = vi.fn();
    renderBoard(board, () => ({ onClick }));

    nudge(card('a'), 5);
    fireEvent.click(card('a'));

    expect(onClick).toHaveBeenCalledTimes(1);
  });
});

describe('KanbanCard', () => {
  const renderCard = (props: Partial<Parameters<typeof KanbanCard>[0]> = {}) =>
    render(
      <KanbanProvider onDragEnd={() => {}}>
        <KanbanBoard id="todo">
          <KanbanCard id="a" name="card a" index={0} parent="todo" {...props} />
        </KanbanBoard>
      </KanbanProvider>
    );

  it('falls back to rendering its name when given no children', () => {
    renderCard();

    expect(screen.getByText('card a').tagName).toBe('P');
  });

  it('renders children in place of its name', () => {
    renderCard({ children: <span>custom body</span> });

    expect(screen.queryByText('card a')).toBeNull();
    expect(screen.getByText('custom body')).not.toBeNull();
  });

  it('calls onClick for a plain click', () => {
    const onClick = vi.fn();
    renderCard({ onClick });

    fireEvent.click(card('a'));

    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it('forwards key presses', () => {
    const onKeyDown = vi.fn();
    renderCard({ onKeyDown });

    fireEvent.keyDown(card('a'), { key: 'Enter' });

    expect(onKeyDown).toHaveBeenCalledTimes(1);
  });

  it('hands its element to an object ref', () => {
    const ref = createRef<HTMLDivElement>();
    renderCard({ forwardedRef: ref });

    expect(ref.current).toBe(card('a'));
  });

  it('hands its element to a callback ref', () => {
    const ref = vi.fn();
    renderCard({ forwardedRef: ref });

    expect(ref).toHaveBeenCalledWith(card('a'));
  });

  it('marks the open card with a ring', () => {
    renderCard({ isOpen: true });

    expect(card('a').className).toContain('ring-2');
  });

  it('does not mark a closed card', () => {
    renderCard({ isOpen: false });

    expect(card('a').className).not.toContain('ring-2');
  });

  it('is not transformed while at rest', () => {
    renderCard();

    expect((card('a') as HTMLElement).style.transform).toBe('none');
  });
});

describe('KanbanHeader', () => {
  it('shows the column name and an add button', () => {
    const onAddTask = vi.fn();
    render(<KanbanHeader name="To Do" color="--x" onAddTask={onAddTask} />);

    expect(screen.getByText('To Do')).not.toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'actions.addTask' }));
    expect(onAddTask).toHaveBeenCalledTimes(1);
  });

  it('renders custom children instead of the default header', () => {
    render(
      <KanbanHeader>
        <span>custom header</span>
      </KanbanHeader>
    );

    expect(screen.getByText('custom header')).not.toBeNull();
    expect(screen.queryByRole('button')).toBeNull();
  });
});
