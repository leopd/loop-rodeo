import { act, fireEvent } from '@testing-library/react';
import { vi } from 'vitest';

// jsdom has no layout engine: every element measures as a zero-size rect at
// the origin, so dnd-kit would see all droppables stacked on top of each other
// and could never resolve a drop. These helpers give chosen elements a fake
// geometry and drive real pointer events through dnd-kit's PointerSensor, so
// drag-and-drop tests exercise the library rather than a mock of it.

export type Box = { x: number; y: number; width: number; height: number };

const boxes = new WeakMap<Element, Box>();

// After a drag, dnd-kit leaves a capture-phase click listener on the
// document for 50ms so the release doesn't also count as a click on the card.
// The document outlives each test, so that window has to pass before the
// next test clicks anything.
const CLICK_SUPPRESSION_MS = 50;
let dragging = false;

/** Wait out dnd-kit's post-drag click suppression. Use in `afterEach`. */
export async function settleDrags() {
  if (!dragging) return;
  dragging = false;
  await new Promise((resolve) =>
    setTimeout(resolve, CLICK_SUPPRESSION_MS + 10)
  );
}

const toDomRect = ({ x, y, width, height }: Box): DOMRect =>
  ({
    x,
    y,
    width,
    height,
    top: y,
    left: x,
    right: x + width,
    bottom: y + height,
    toJSON: () => ({}),
  }) as DOMRect;

// Boards registered with `layoutKanban`, laid out from their live DOM on
// every measurement, so cards that move during a drag are measured where
// they now are.
let boards: Element[] = [];

/**
 * Make `getBoundingClientRect` report the boxes given to `place`, or the live
 * kanban layout for boards passed to `layoutKanban`. Call once per test file
 * (in `beforeEach`); `restoreMocks` in the vitest config undoes it.
 */
export function installFakeLayout() {
  boards = [];
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(
    function (this: Element) {
      return toDomRect(
        boxes.get(this) ??
          kanbanBox(this) ?? { x: 0, y: 0, width: 0, height: 0 }
      );
    }
  );
}

export function place(el: Element, box: Box) {
  boxes.set(el, box);
}

const centre = (el: Element) => {
  const r = el.getBoundingClientRect();
  return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
};

type Point = { x: number; y: number };

/**
 * Press on `source` and move to `to`, in the steps a real pointer would take,
 * leaving the pointer down. The PointerSensor only activates after the
 * pointer has travelled its activation distance, so the first move is a
 * small nudge.
 */
export function beginDrag(source: Element, to: Point) {
  const from = centre(source);
  const pointer = (p: Point) => ({
    clientX: p.x,
    clientY: p.y,
    button: 0,
    isPrimary: true,
  });

  dragging = true;
  fireEvent.pointerDown(source, pointer(from));
  // Everything after the press goes to the document, which is where dnd-kit
  // listens: the card may be remounted elsewhere mid-drag (moving between
  // columns), and events fired on the detached original would go nowhere.
  const doc = source.ownerDocument;
  // Cross the activation distance before heading for the target, otherwise
  // the sensor never activates for short drags.
  fireEvent.pointerMove(doc, pointer({ x: from.x, y: from.y + 10 }));
  fireEvent.pointerMove(doc, pointer(to));
  // dnd-kit measures droppables and resolves collisions in effects after the
  // move, and the board may rearrange itself in response. A real pointer
  // keeps reporting its position meanwhile; do the same so the drop is
  // resolved against the settled layout.
  act(() => {});
  fireEvent.pointerMove(doc, pointer({ x: to.x, y: to.y + 1 }));
  fireEvent.pointerMove(doc, pointer(to));
  act(() => {});

  return {
    release: () => fireEvent.pointerUp(doc, pointer(to)),
    cancel: () => fireEvent.keyDown(document, { key: 'Escape' }),
  };
}

/** Press on `source`, move to `to`, and release. */
export function drag(source: Element, to: Point) {
  beginDrag(source, to).release();
}

/** Press and release without moving far enough to start a drag. */
export function nudge(source: Element, distance: number) {
  const from = centre(source);
  const pointer = (p: Point) => ({
    clientX: p.x,
    clientY: p.y,
    button: 0,
    isPrimary: true,
  });

  dragging = true;
  fireEvent.pointerDown(source, pointer(from));
  fireEvent.pointerMove(
    source.ownerDocument,
    pointer({ x: from.x, y: from.y + distance })
  );
  fireEvent.pointerUp(
    source.ownerDocument,
    pointer({ x: from.x, y: from.y + distance })
  );
}

export const COLUMN_WIDTH = 200;
export const HEADER_HEIGHT = 40;
export const CARD_HEIGHT = 60;
const COLUMN_HEIGHT = 1000;

/**
 * Lay a rendered kanban out as a row of columns with cards stacked top to
 * bottom, following the DOM: each child of the board grid is a column, and
 * each draggable inside it is a card. The layout tracks the DOM, so cards
 * added, removed or moved later are measured where they end up.
 */
export function layoutKanban(container: Element) {
  boards.push(container.firstElementChild!);
}

const CARD_SELECTOR = '[aria-roledescription]';

function kanbanBox(el: Element): Box | undefined {
  for (const grid of boards) {
    const columns = Array.from(grid.children);

    const c = columns.indexOf(el);
    if (c >= 0) {
      return {
        x: c * COLUMN_WIDTH,
        y: 0,
        width: COLUMN_WIDTH,
        height: COLUMN_HEIGHT,
      };
    }

    if (!el.matches(CARD_SELECTOR)) continue;
    const column = columns.find((col) => col.contains(el));
    if (!column) continue;
    const i = Array.from(column.querySelectorAll(CARD_SELECTOR)).indexOf(el);
    return {
      x: columns.indexOf(column) * COLUMN_WIDTH + 10,
      y: HEADER_HEIGHT + i * CARD_HEIGHT,
      width: COLUMN_WIDTH - 20,
      height: CARD_HEIGHT,
    };
  }
  return undefined;
}

/** A point in the empty space below any cards in column `c`. */
export const emptySpaceIn = (c: number) => ({
  x: c * COLUMN_WIDTH + COLUMN_WIDTH / 2,
  y: COLUMN_HEIGHT - 50,
});

/** The centre of the card slot at index `i` in column `c`. */
export const slotIn = (c: number, i: number) => ({
  x: c * COLUMN_WIDTH + COLUMN_WIDTH / 2,
  y: HEADER_HEIGHT + i * CARD_HEIGHT + CARD_HEIGHT / 2,
});

/** A point to the right of every column. */
export const offBoard = (columnCount: number) => ({
  x: columnCount * COLUMN_WIDTH + 500,
  y: 100,
});
