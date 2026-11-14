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
    React.useEffect(() => {
      stub.mounts.current += 1;
    }, []);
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
      { 'data-testid': 'virtuoso', className: props.className },
      Header ? React.createElement(Header, { context, key: 'h' }) : null,
      ...data.map((item: unknown, index: number) =>
        React.createElement(
          'div',
          { 'data-testid': 'row', key: computeItemKey(index, item, context) },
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
});
