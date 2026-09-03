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
}));

vi.mock('react-virtuoso', async () => {
  const React = await import('react');
  const Virtuoso = React.forwardRef(function Virtuoso(
    props: Record<string, any>,
    ref: React.Ref<unknown>
  ) {
    stub.props.current = props;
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
        data={{ data: rows('a') }}
        initialLocation={{ index: 'LAST', align: 'end' }}
        ItemContent={Item}
      />
    );

    expect(virtuosoProps().initialTopMostItemIndex).toStrictEqual({
      index: 'LAST',
      align: 'end',
      behavior: undefined,
    });
  });

  it('maps start-no-overflow onto start, which react-virtuoso understands', () => {
    const ref = createRef<VirtuosoMessageListMethods<Row, Ctx>>();
    render(
      <VirtuosoMessageList<Row, Ctx>
        ref={ref}
        data={{ data: rows('a') }}
        ItemContent={Item}
      />
    );

    ref.current?.scrollToItem({ index: 3, align: 'start-no-overflow' });

    expect(stub.scrollToIndex).toHaveBeenCalledWith({
      index: 3,
      align: 'start',
      behavior: undefined,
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
  });
});
