import { createRef } from 'react';
import { cleanup, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import {
  VirtuosoMessageList,
  type DataWithScrollModifier,
  type VirtuosoMessageListMethods,
} from './MessageList';

// `MessageList` is an adapter: it translates the commercial message-list API
// onto the free `Virtuoso` list. So the thing worth testing is the translation
// itself, not `Virtuoso`'s own scrolling — which is why we stub it out here and
// assert on the props it receives. (jsdom reports zero-height elements anyway,
// so a real Virtuoso would render no rows at all.)
const stub = vi.hoisted(() => ({
  props: { current: null as Record<string, any> | null },
  scrollToIndex: vi.fn(),
  /** Incremented on every fresh mount, so a remount is observable. */
  mounts: { current: 0 },
}));

vi.mock('react-virtuoso', async () => {
  const React = await import('react');
  const Virtuoso = React.forwardRef(function Virtuoso(
    props: Record<string, any>,
    ref: React.Ref<unknown>
  ) {
    stub.props.current = props;
    const root = React.useRef<HTMLDivElement | null>(null);
    const { scrollerRef } = props;
    React.useEffect(() => {
      stub.mounts.current += 1;
    }, []);
    React.useEffect(() => {
      scrollerRef?.(root.current);
      return () => scrollerRef?.(null);
    }, [scrollerRef]);
    React.useImperativeHandle(
      ref,
      () => ({ scrollToIndex: stub.scrollToIndex }),
      []
    );

    const {
      data = [],
      context,
      itemContent,
      computeItemKey,
      components,
    } = props;
    const Header = components?.Header;
    const Footer = components?.Footer;

    return React.createElement(
      'div',
      { 'data-testid': 'virtuoso', className: props.className, ref: root },
      Header ? React.createElement(Header, { context, key: 'h' }) : null,
      ...data.map((item: unknown, index: number) =>
        React.createElement(
          'div',
          {
            'data-testid': 'row',
            // The attribute the real list puts on each row it mounts.
            'data-item-index': index,
            key: computeItemKey(index, item, context),
          },
          itemContent(index, item, context)
        )
      ),
      Footer ? React.createElement(Footer, { context, key: 'f' }) : null
    );
  });
  return { Virtuoso };
});

interface Row {
  id: string;
  text: string;
}

interface Ctx {
  suffix: string;
}

const rows = (...ids: string[]): Row[] =>
  ids.map((id) => ({ id, text: `row-${id}` }));

const Item = ({ data, context }: { data: Row; context: Ctx }) => (
  <span>
    {data.text}
    {context?.suffix}
  </span>
);

const key = ({ data }: { data: Row }) => `k-${data.id}`;

const virtuosoProps = () => {
  const props = stub.props.current;
  if (!props) throw new Error('Virtuoso was never rendered');
  return props;
};

beforeEach(() => {
  // Vitest runs without globals, so RTL never registers its automatic cleanup
  // and components from earlier tests would stay mounted.
  cleanup();
  stub.props.current = null;
  stub.mounts.current = 0;
  stub.scrollToIndex.mockClear();
  // Run scroll callbacks synchronously so tests don't have to wait a frame.
  vi.spyOn(window, 'requestAnimationFrame').mockImplementation((cb) => {
    cb(0);
    return 0;
  });
});

describe('VirtuosoMessageList', () => {
  it('renders a placeholder and no list until data arrives', () => {
    const { container } = render(
      <VirtuosoMessageList<Row, Ctx> data={null} className="h-full" />
    );

    expect(screen.queryByTestId('virtuoso')).toBeNull();
    expect(container.querySelector('.h-full')).not.toBeNull();
  });

  it('passes items, keys, context, header and footer through', () => {
    render(
      <VirtuosoMessageList<Row, Ctx>
        data={{ data: rows('a', 'b') }}
        context={{ suffix: '!' }}
        ItemContent={Item}
        computeItemKey={key}
        Header={() => <span>header</span>}
        Footer={() => <span>footer</span>}
      />
    );

    expect(
      screen.getAllByTestId('row').map((el) => el.textContent)
    ).toStrictEqual(['row-a!', 'row-b!']);
    expect(screen.getByText('header')).toBeDefined();
    expect(screen.getByText('footer')).toBeDefined();
    expect(virtuosoProps().data).toHaveLength(2);
  });

  it('seeds the mount position from initialLocation', () => {
    render(
      <VirtuosoMessageList<Row, Ctx>
        data={{ data: rows('a', 'b', 'c') }}
        initialLocation={{ index: 'LAST', align: 'end' }}
        ItemContent={Item}
      />
    );

    // `LAST` is the commercial API's spelling; react-virtuoso only takes a
    // number here, so it has to be resolved against the list.
    expect(virtuosoProps().initialTopMostItemIndex).toStrictEqual({
      index: 2,
      align: 'end',
      behavior: undefined,
      offset: undefined,
    });
  });

  describe('index resolution', () => {
    const scrollTo = (location: any, data = rows('a', 'b', 'c')) => {
      const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
      render(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          data={{ data }}
          ItemContent={Item}
        />
      );
      ref.current?.scrollToItem(location);
      return stub.scrollToIndex.mock.calls[0]?.[0];
    };

    it('maps start-no-overflow onto start, which react-virtuoso understands', () => {
      expect(scrollTo({ index: 1, align: 'start-no-overflow' })).toStrictEqual({
        index: 1,
        align: 'start',
        behavior: undefined,
        offset: undefined,
      });
    });

    it('clamps an index past the end to the last row', () => {
      // react-virtuoso ignores an index it cannot find, which the user reads as
      // the scroll simply not happening.
      expect(scrollTo({ index: 99, align: 'start' })?.index).toBe(2);
    });

    it('clamps a negative index to the first row', () => {
      expect(scrollTo({ index: -5, align: 'start' })?.index).toBe(0);
    });

    it('resolves LAST against the current list', () => {
      expect(scrollTo({ index: 'LAST', align: 'end' })?.index).toBe(2);
    });

    it('survives an empty list', () => {
      expect(scrollTo({ index: 'LAST' }, [])?.index).toBe(0);
    });
  });

  describe('followOutput', () => {
    const followOutputFor = (modifier?: DataWithScrollModifier<Row>) => {
      render(
        <VirtuosoMessageList<Row, Ctx>
          data={modifier ?? { data: rows('a') }}
          ItemContent={Item}
        />
      );
      return virtuosoProps().followOutput as (
        atBottom: boolean
      ) => string | false;
    };

    it('follows smoothly while auto-scroll is on and the user is at the bottom', () => {
      const followOutput = followOutputFor({
        data: rows('a'),
        scrollModifier: { type: 'auto-scroll-to-bottom', autoScroll: 'smooth' },
      });

      expect(followOutput(true)).toBe('smooth');
    });

    it('honours a non-animated auto-scroll', () => {
      const followOutput = followOutputFor({
        data: rows('a'),
        scrollModifier: { type: 'auto-scroll-to-bottom', autoScroll: 'auto' },
      });

      expect(followOutput(true)).toBe('auto');
    });

    it('does not yank the view when the user has scrolled up', () => {
      const followOutput = followOutputFor({
        data: rows('a'),
        scrollModifier: { type: 'auto-scroll-to-bottom', autoScroll: 'smooth' },
      });

      expect(followOutput(false)).toBe(false);
    });

    it('does not follow under a non-auto-scroll modifier', () => {
      const followOutput = followOutputFor({
        data: rows('a'),
        scrollModifier: {
          type: 'item-location',
          location: { index: 0, align: 'start' },
        },
      });

      expect(followOutput(true)).toBe(false);
    });
  });

  describe('item-location modifiers', () => {
    it('leaves the first batch to initialTopMostItemIndex', () => {
      const { rerender } = render(
        <VirtuosoMessageList<Row, Ctx> data={null} ItemContent={Item} />
      );

      rerender(
        <VirtuosoMessageList<Row, Ctx>
          data={{
            data: rows('a', 'b'),
            scrollModifier: {
              type: 'item-location',
              location: { index: 'LAST', align: 'end' },
            },
          }}
          ItemContent={Item}
        />
      );

      expect(stub.scrollToIndex).not.toHaveBeenCalled();
    });

    it('scrolls explicitly on later batches', () => {
      const first: DataWithScrollModifier<Row> = { data: rows('a') };
      const { rerender } = render(
        <VirtuosoMessageList<Row, Ctx> data={first} ItemContent={Item} />
      );
      expect(stub.scrollToIndex).not.toHaveBeenCalled();

      rerender(
        <VirtuosoMessageList<Row, Ctx>
          data={{
            data: rows('a', 'b'),
            scrollModifier: {
              type: 'item-location',
              location: { index: 1, align: 'start', behavior: 'auto' },
              purgeItemSizes: true,
            },
          }}
          ItemContent={Item}
        />
      );

      expect(stub.scrollToIndex).toHaveBeenCalledWith({
        index: 1,
        align: 'start',
        behavior: 'auto',
      });
    });

    // `purgeItemSizes` was silently ignored for a month: the flag existed in the
    // type, the call sites set it, and nothing read it. react-virtuoso caches
    // row heights by index, so after a collapse it computed scroll offsets from
    // heights belonging to rows that were no longer there — landing the viewport
    // past the real content, which reads as "I pressed collapse and nothing
    // happened". These assert the flag does something.
    describe('purgeItemSizes', () => {
      const update = (
        first: DataWithScrollModifier<Row>,
        second: DataWithScrollModifier<Row>
      ) => {
        const { rerender } = render(
          <VirtuosoMessageList<Row, Ctx>
            data={first}
            ItemContent={Item}
            computeItemKey={key}
          />
        );
        const mountsBefore = stub.mounts.current;
        rerender(
          <VirtuosoMessageList<Row, Ctx>
            data={second}
            ItemContent={Item}
            computeItemKey={key}
          />
        );
        return { remounted: stub.mounts.current > mountsBefore };
      };

      const collapse: DataWithScrollModifier<Row> = {
        // Rows b and c are gone, so every cached height from index 1 on now
        // describes a different row.
        data: rows('a', 'd'),
        scrollModifier: {
          type: 'item-location',
          location: { index: 1, align: 'start-no-overflow' },
          purgeItemSizes: true,
        },
      };

      it('remounts the list so nothing stale is left to measure from', () => {
        const { remounted } = update(
          { data: rows('a', 'b', 'c', 'd') },
          collapse
        );

        expect(remounted).toBe(true);
      });

      it('lands the target through the fresh mount instead of scrolling', () => {
        update({ data: rows('a', 'b', 'c', 'd') }, collapse);

        expect(virtuosoProps().initialTopMostItemIndex).toStrictEqual({
          index: 1,
          align: 'start',
          behavior: undefined,
          offset: undefined,
        });
        // A scroll issued against the old measurements is the bug, not the fix.
        expect(stub.scrollToIndex).not.toHaveBeenCalled();
      });

      it('hands the shortened list to the new mount', () => {
        update({ data: rows('a', 'b', 'c', 'd') }, collapse);

        expect(virtuosoProps().data).toHaveLength(2);
      });

      it('leaves a pure append alone, so streaming does not thrash', () => {
        // Appending keeps every existing index on the same row, so the cached
        // heights are still right and a remount would just destroy work.
        const { remounted } = update(
          { data: rows('a', 'b') },
          {
            data: rows('a', 'b', 'c'),
            scrollModifier: {
              type: 'item-location',
              location: { index: 2, align: 'start' },
              purgeItemSizes: true,
            },
          }
        );

        expect(remounted).toBe(false);
        expect(stub.scrollToIndex).toHaveBeenCalledWith({
          index: 2,
          align: 'start',
          behavior: undefined,
          offset: undefined,
        });
      });

      it('does not remount when the flag is absent', () => {
        const { remounted } = update(
          { data: rows('a', 'b', 'c', 'd') },
          {
            data: rows('a', 'd'),
            scrollModifier: {
              type: 'item-location',
              location: { index: 1, align: 'start' },
            },
          }
        );

        expect(remounted).toBe(false);
        expect(stub.scrollToIndex).toHaveBeenCalled();
      });

      it('keeps reporting the rows that were really on screen across the remount', () => {
        const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
        const { rerender } = render(
          <VirtuosoMessageList<Row, Ctx>
            ref={ref}
            data={{ data: rows('a', 'b', 'c', 'd') }}
            ItemContent={Item}
            computeItemKey={key}
          />
        );
        // Row 'b' was the only one on screen. Index 1 of the shortened list is
        // 'd' — a row that was never visible — so reusing the range against the
        // new items would confidently report the wrong anchor. The range stays
        // pinned to the items it described: 'b' is the honest answer until the
        // fresh mount reports, and the caller can map it back to its turn.
        virtuosoProps().rangeChanged({ startIndex: 1, endIndex: 1 });

        rerender(
          <VirtuosoMessageList<Row, Ctx>
            ref={ref}
            data={collapse}
            ItemContent={Item}
            computeItemKey={key}
          />
        );

        expect(
          ref.current?.data.getCurrentlyRendered().map((row) => row.id)
        ).toStrictEqual(['b']);
      });
    });

    it('does not re-scroll when the same data object re-renders', () => {
      const first: DataWithScrollModifier<Row> = { data: rows('a') };
      const second: DataWithScrollModifier<Row> = {
        data: rows('a', 'b'),
        scrollModifier: {
          type: 'item-location',
          location: { index: 1, align: 'start' },
        },
      };
      const { rerender } = render(
        <VirtuosoMessageList<Row, Ctx> data={first} ItemContent={Item} />
      );
      rerender(
        <VirtuosoMessageList<Row, Ctx> data={second} ItemContent={Item} />
      );
      expect(stub.scrollToIndex).toHaveBeenCalledTimes(1);

      rerender(
        <VirtuosoMessageList<Row, Ctx>
          data={second}
          context={{ suffix: 'changed' }}
          ItemContent={Item}
        />
      );

      expect(stub.scrollToIndex).toHaveBeenCalledTimes(1);
    });
  });

  describe('data.getCurrentlyRendered', () => {
    const setup = () => {
      const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
      render(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          data={{ data: rows('a', 'b', 'c', 'd') }}
          ItemContent={Item}
        />
      );
      return ref;
    };

    it('is empty before Virtuoso reports a range', () => {
      expect(setup().current?.data.getCurrentlyRendered()).toStrictEqual([]);
    });

    it('returns the visible slice, end-inclusive', () => {
      const ref = setup();

      virtuosoProps().rangeChanged({ startIndex: 1, endIndex: 2 });

      expect(
        ref.current?.data.getCurrentlyRendered().map((row) => row.id)
      ).toStrictEqual(['b', 'c']);
    });

    it('slices the items the range was reported for, not the current ones', () => {
      // Data can change before Virtuoso reports a fresh range — a collapse
      // removing rows, a backfill prepending them. Until it does, the honest
      // viewport is the old rows at the old indices; the new list at those
      // indices holds different rows entirely.
      const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
      const { rerender } = render(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          data={{ data: rows('a', 'b', 'c', 'd') }}
          ItemContent={Item}
          computeItemKey={key}
        />
      );
      virtuosoProps().rangeChanged({ startIndex: 2, endIndex: 3 });

      rerender(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          // No scroll modifier at all: a plain data swap, no remount.
          data={{ data: rows('x', 'y', 'c', 'd') }}
          ItemContent={Item}
          computeItemKey={key}
        />
      );

      expect(
        ref.current?.data.getCurrentlyRendered().map((row) => row.id)
      ).toStrictEqual(['c', 'd']);
    });

    it('switches to the new list once a fresh range arrives', () => {
      const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
      const { rerender } = render(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          data={{ data: rows('a', 'b', 'c', 'd') }}
          ItemContent={Item}
          computeItemKey={key}
        />
      );
      virtuosoProps().rangeChanged({ startIndex: 1, endIndex: 2 });

      rerender(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          data={{ data: rows('x', 'y') }}
          ItemContent={Item}
          computeItemKey={key}
        />
      );
      virtuosoProps().rangeChanged({ startIndex: 0, endIndex: 1 });

      expect(
        ref.current?.data.getCurrentlyRendered().map((row) => row.id)
      ).toStrictEqual(['x', 'y']);
    });
  });

  describe('isAtBottom', () => {
    const setup = () => {
      const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
      render(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          data={{ data: rows('a', 'b') }}
          ItemContent={Item}
        />
      );
      return ref;
    };

    it('assumes the end of the list until told otherwise', () => {
      // A list opens at its end, and reports where it is only after settling.
      expect(setup().current?.isAtBottom()).toBe(true);
    });

    it('follows what Virtuoso reports', () => {
      const ref = setup();

      virtuosoProps().atBottomStateChange(false);
      expect(ref.current?.isAtBottom()).toBe(false);

      virtuosoProps().atBottomStateChange(true);
      expect(ref.current?.isAtBottom()).toBe(true);
    });
  });

  describe('following the end', () => {
    // A list that was sent to its end, and that the user hasn't touched since,
    // counts as following it — whatever the list itself reports while rows
    // are still arriving faster than it can scroll.
    const END = { index: 'LAST', align: 'end' } as const;
    const open = () => {
      const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
      const view = render(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          data={{ data: rows('a', 'b') }}
          initialLocation={END}
          ItemContent={Item}
          computeItemKey={key}
        />
      );
      const update = (data: DataWithScrollModifier<Row>) =>
        view.rerender(
          <VirtuosoMessageList<Row, Ctx>
            ref={ref}
            data={data}
            initialLocation={END}
            ItemContent={Item}
            computeItemKey={key}
          />
        );
      return { ref, update };
    };
    const follow: DataWithScrollModifier<Row>['scrollModifier'] = {
      type: 'auto-scroll-to-bottom',
      autoScroll: 'smooth',
    };

    it('holds while the list reports it has fallen behind', () => {
      const { ref } = open();

      virtuosoProps().atBottomStateChange(false);

      expect(ref.current?.isAtBottom()).toBe(true);
    });

    it('keeps following output that arrives in that state', () => {
      const { update } = open();
      update({ data: rows('a', 'b', 'c'), scrollModifier: follow });

      expect(virtuosoProps().followOutput(false)).toBe('smooth');
    });

    it.each(['wheel', 'touchmove', 'pointerdown', 'keydown'])(
      'ends when the user reaches for the list (%s)',
      (type) => {
        const { ref, update } = open();
        virtuosoProps().atBottomStateChange(false);

        screen.getByTestId('virtuoso').dispatchEvent(new Event(type));

        expect(ref.current?.isAtBottom()).toBe(false);
        update({ data: rows('a', 'b', 'c'), scrollModifier: follow });
        expect(virtuosoProps().followOutput(false)).toBe(false);
      }
    );

    it('resumes when the user scrolls back down to the end', () => {
      const { ref } = open();
      screen.getByTestId('virtuoso').dispatchEvent(new Event('wheel'));
      virtuosoProps().atBottomStateChange(false);
      expect(ref.current?.isAtBottom()).toBe(false);

      virtuosoProps().atBottomStateChange(true);

      expect(ref.current?.isAtBottom()).toBe(true);
    });

    it('resumes when the list is sent to the end again', () => {
      const { ref, update } = open();
      screen.getByTestId('virtuoso').dispatchEvent(new Event('wheel'));
      virtuosoProps().atBottomStateChange(false);

      update({
        data: rows('x', 'a', 'b'),
        scrollModifier: {
          type: 'item-location',
          location: END,
          purgeItemSizes: true,
        },
      });
      // The fresh mount hasn't reported anything yet.
      expect(ref.current?.isAtBottom()).toBe(true);
    });

    it('ends when the list is sent anywhere else', () => {
      const { ref, update } = open();
      virtuosoProps().atBottomStateChange(false);

      update({
        data: rows('a'),
        scrollModifier: {
          type: 'item-location',
          location: { index: 0, align: 'start-no-overflow' },
          purgeItemSizes: true,
        },
      });

      expect(ref.current?.isAtBottom()).toBe(false);
    });

    it('does not apply to a list that was never sent to its end', () => {
      const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
      render(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          data={{ data: rows('a', 'b') }}
          ItemContent={Item}
        />
      );

      virtuosoProps().atBottomStateChange(false);

      expect(ref.current?.isAtBottom()).toBe(false);
    });
  });

  /**
   * Give the stubbed list a layout: rows at fixed offsets within the content,
   * seen through a scroller whose `scrollTop` moves them, as in a browser.
   * (jsdom lays nothing out — every rect is zero.)
   */
  const layOut = (contentTops: Record<number, number>) => {
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(
      function (this: Element) {
        const index = (this as HTMLElement).dataset?.itemIndex;
        const scroller = this.closest('[data-testid="virtuoso"]');
        const top =
          index !== undefined && index in contentTops && scroller
            ? contentTops[Number(index)] - scroller.scrollTop
            : 0;
        return { top } as DOMRect;
      }
    );
  };

  describe('data.getOffsetFromTop', () => {
    const setup = () => {
      const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
      render(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          data={{ data: rows('a', 'b', 'c') }}
          ItemContent={Item}
        />
      );
      return ref;
    };
    const is = (id: string) => (row: Row) => row.id === id;

    it('measures a mounted row against the top of the viewport', () => {
      const ref = setup();
      layOut({ 0: 0, 1: 200, 2: 500 });
      screen.getByTestId('virtuoso').scrollTop = 240;

      // Row b starts 40px above the top edge; row c 260px below it.
      expect(ref.current?.data.getOffsetFromTop(is('b'))).toBe(-40);
      expect(ref.current?.data.getOffsetFromTop(is('c'))).toBe(260);
    });

    it('is null for an item that is not in the list', () => {
      const ref = setup();
      layOut({ 0: 0, 1: 200, 2: 500 });

      expect(ref.current?.data.getOffsetFromTop(is('nope'))).toBeNull();
    });

    it('is null for an item with no row mounted', () => {
      // What virtualization does to anything well off screen.
      const ref = setup();
      layOut({ 0: 0, 1: 200, 2: 500 });
      screen.getAllByTestId('row')[2].remove();

      expect(ref.current?.data.getOffsetFromTop(is('c'))).toBeNull();
    });

    it('is null before there is a list', () => {
      const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
      render(
        <VirtuosoMessageList<Row, Ctx>
          ref={ref}
          data={null}
          ItemContent={Item}
        />
      );

      expect(ref.current?.data.getOffsetFromTop(is('a'))).toBeNull();
    });
  });

  describe('location offset', () => {
    const first: DataWithScrollModifier<Row> = {
      data: rows('a', 'b', 'c', 'd'),
    };

    it('lands a fresh mount with the offset applied', () => {
      const { rerender } = render(
        <VirtuosoMessageList<Row, Ctx>
          data={first}
          ItemContent={Item}
          computeItemKey={key}
        />
      );

      rerender(
        <VirtuosoMessageList<Row, Ctx>
          data={{
            data: rows('a', 'd'),
            scrollModifier: {
              type: 'item-location',
              location: { index: 1, align: 'start-no-overflow', offset: 40 },
              purgeItemSizes: true,
            },
          }}
          ItemContent={Item}
          computeItemKey={key}
        />
      );

      expect(virtuosoProps().initialTopMostItemIndex).toMatchObject({
        index: 1,
        align: 'start',
        offset: 40,
      });
    });

    it('passes the offset along with an explicit scroll', () => {
      const { rerender } = render(
        <VirtuosoMessageList<Row, Ctx>
          data={first}
          ItemContent={Item}
          computeItemKey={key}
        />
      );

      rerender(
        <VirtuosoMessageList<Row, Ctx>
          data={{
            data: rows('a', 'b', 'c', 'd', 'e'),
            scrollModifier: {
              type: 'item-location',
              location: { index: 2, align: 'start', offset: -15 },
            },
          }}
          ItemContent={Item}
          computeItemKey={key}
        />
      );

      expect(stub.scrollToIndex).toHaveBeenCalledWith(
        expect.objectContaining({ index: 2, offset: -15 })
      );
    });
  });

  describe('hold-item', () => {
    // Rows swapped in place below a row that must not move: a turn being
    // expanded or collapsed under the prompt the user has just clicked.
    const before: DataWithScrollModifier<Row> = { data: rows('a', 'b', 'c') };
    const holding = (
      index: number,
      top: number
    ): DataWithScrollModifier<Row> => ({
      data: rows('a', 'b', 'x', 'y', 'c'),
      scrollModifier: { type: 'hold-item', index, top },
    });

    const swap = (next: DataWithScrollModifier<Row>, onSwap?: () => void) => {
      const { rerender } = render(
        <VirtuosoMessageList<Row, Ctx>
          data={before}
          ItemContent={Item}
          computeItemKey={key}
        />
      );
      const scroller = screen.getByTestId('virtuoso');
      const mountsBefore = stub.mounts.current;
      onSwap?.();
      rerender(
        <VirtuosoMessageList<Row, Ctx>
          data={next}
          ItemContent={Item}
          computeItemKey={key}
        />
      );
      return { scroller, remounted: stub.mounts.current > mountsBefore };
    };

    it('swaps the rows without remounting or scrolling', () => {
      layOut({ 0: 0, 1: 600 });
      const { scroller, remounted } = swap(holding(1, 100), () => {
        screen.getByTestId('virtuoso').scrollTop = 500;
      });

      expect(remounted).toBe(false);
      expect(virtuosoProps().data.map((r: Row) => r.id)).toStrictEqual([
        'a',
        'b',
        'x',
        'y',
        'c',
      ]);
      // Row b is still 100px down the viewport, so there is nothing to fix.
      expect(scroller.scrollTop).toBe(500);
      expect(stub.scrollToIndex).not.toHaveBeenCalled();
    });

    it('puts the row back when the swap moved it', () => {
      // Replacing the last rows makes the list momentarily shorter; the
      // browser clamps the scroll offset to fit and leaves it there once the
      // list has grown again. Here that left row b 30px lower than it was.
      layOut({ 0: 0, 1: 600 });
      const { scroller } = swap(holding(1, 100), () => {
        screen.getByTestId('virtuoso').scrollTop = 470;
      });

      expect(scroller.scrollTop).toBe(500);
    });

    it('asks the list to find the row when it is no longer mounted', () => {
      // Thrown so far that the row to hold has been virtualized away.
      layOut({ 0: 0 });
      swap(holding(7, 100));

      expect(stub.scrollToIndex).toHaveBeenCalledWith({
        index: 7,
        align: 'start',
        offset: -100,
      });
    });

    describe('over the following frames', () => {
      let frames: (FrameRequestCallback | null)[];
      const nextFrame = () => {
        const due = frames;
        frames = [];
        for (const cb of due) cb?.(0);
      };

      beforeEach(() => {
        frames = [];
        vi.spyOn(window, 'requestAnimationFrame').mockImplementation((cb) => {
          frames.push(cb);
          return frames.length;
        });
        vi.spyOn(window, 'cancelAnimationFrame').mockImplementation((id) => {
          frames[id - 1] = null;
        });
      });

      it('keeps checking while the list settles', () => {
        // The list re-renders as it measures the new rows; the drift can show
        // up a frame or two after the swap rather than at once.
        layOut({ 0: 0, 1: 600 });
        const { scroller } = swap(holding(1, 100), () => {
          screen.getByTestId('virtuoso').scrollTop = 500;
        });
        expect(scroller.scrollTop).toBe(500);

        scroller.scrollTop = 480; // clamped by a later re-render
        nextFrame();

        expect(scroller.scrollTop).toBe(500);
      });

      it('stops checking after a while', () => {
        layOut({ 0: 0, 1: 600 });
        const { scroller } = swap(holding(1, 100), () => {
          screen.getByTestId('virtuoso').scrollTop = 500;
        });
        for (let i = 0; i < 30; i++) nextFrame();

        scroller.scrollTop = 480;
        nextFrame();

        expect(scroller.scrollTop).toBe(480);
      });

      it('lets go the moment the user scrolls', () => {
        // Putting the row back after that would be fighting the user.
        layOut({ 0: 0, 1: 600 });
        const { scroller } = swap(holding(1, 100), () => {
          screen.getByTestId('virtuoso').scrollTop = 500;
        });

        scroller.dispatchEvent(new Event('wheel'));
        scroller.scrollTop = 300;
        nextFrame();

        expect(scroller.scrollTop).toBe(300);
      });

      it('lets go when the rows change again', () => {
        layOut({ 0: 0, 1: 600 });
        const { rerender } = render(
          <VirtuosoMessageList<Row, Ctx>
            data={before}
            ItemContent={Item}
            computeItemKey={key}
          />
        );
        const scroller = screen.getByTestId('virtuoso');
        scroller.scrollTop = 500;
        rerender(
          <VirtuosoMessageList<Row, Ctx>
            data={holding(1, 100)}
            ItemContent={Item}
            computeItemKey={key}
          />
        );

        // Streaming output arrives; nothing is being held any more.
        rerender(
          <VirtuosoMessageList<Row, Ctx>
            data={{ data: rows('a', 'b', 'x', 'y', 'c', 'd') }}
            ItemContent={Item}
            computeItemKey={key}
          />
        );
        scroller.scrollTop = 300;
        nextFrame();

        expect(scroller.scrollTop).toBe(300);
      });
    });
  });
});

describe('onAtBottomChange', () => {
  const list = (onAtBottomChange?: (atBottom: boolean) => void) => (
    <VirtuosoMessageList<string>
      data={{ data: ['a', 'b'] }}
      ItemContent={({ data }) => <span>{data}</span>}
      onAtBottomChange={onAtBottomChange}
    />
  );

  it('passes on what the list reports about resting at the end', () => {
    const onAtBottomChange = vi.fn();
    render(list(onAtBottomChange));

    stub.props.current!.atBottomStateChange(false);
    stub.props.current!.atBottomStateChange(true);

    expect(onAtBottomChange.mock.calls).toEqual([[false], [true]]);
  });

  it('reaches the current callback without handing the list a new one', () => {
    // A new function identity on every render must not make Virtuoso
    // resubscribe.
    const first = vi.fn();
    const second = vi.fn();
    const view = render(list(first));
    const handed = stub.props.current!.atBottomStateChange;

    view.rerender(list(second));
    expect(stub.props.current!.atBottomStateChange).toBe(handed);

    stub.props.current!.atBottomStateChange(false);
    expect(first).not.toHaveBeenCalled();
    expect(second).toHaveBeenCalledWith(false);
  });

  it('is optional', () => {
    render(list());
    expect(() => stub.props.current!.atBottomStateChange(false)).not.toThrow();
  });
});
