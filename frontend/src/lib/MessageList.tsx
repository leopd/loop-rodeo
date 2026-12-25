/**
 * A drop-in replacement for `@virtuoso.dev/message-list`, built on the
 * MIT-licensed `react-virtuoso`.
 *
 * The upstream message list is a commercial component: without a license key it
 * refuses to render on anything but `localhost`, which breaks the app when it's
 * served over Tailscale or any other non-local host. This shim keeps the same
 * API surface (`data` + `ScrollModifier`, `ItemContent`, `computeItemKey`,
 * `scrollToItem`, `data.getCurrentlyRendered`) so the call sites read the same,
 * and maps it onto the free `Virtuoso` list. `isAtBottom`, `getOffsetFromTop`,
 * `ItemLocation.offset` and the `hold-item` modifier are additions.
 *
 * Known differences from the commercial component:
 * - `purgeItemSizes` is honoured by remounting the list (see below), not by a
 *   dedicated API, so it costs a rebuild of the visible rows.
 * - Auto-scroll follows appended *items*. An item that grows taller in place
 *   (a streaming message) doesn't re-trigger the follow.
 */
import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ComponentType,
  type CSSProperties,
  type Key,
  type ReactElement,
  type Ref,
} from 'react';
import {
  Virtuoso,
  type FlatIndexLocationWithAlign,
  type ListRange,
  type VirtuosoHandle,
} from 'react-virtuoso';

export interface ItemLocation {
  index: number | 'LAST';
  /**
   * `start-no-overflow` means "align to start, but never scroll past the end".
   * `react-virtuoso` has no such mode, so it maps to `start`; what actually
   * delivers the guarantee is the index being resolved into the list (an
   * out-of-range index makes `scrollToIndex` a silent no-op) plus the scroller
   * clamping its own offset — which is only correct off fresh measurements,
   * hence `purgeItemSizes`.
   */
  align?: 'start' | 'center' | 'end' | 'start-no-overflow';
  behavior?: 'auto' | 'smooth';
  /**
   * Pixels to scroll past where `align` would stop. With `start`, a negative
   * value leaves that much room above the row — which is how a row is put
   * back at the height it was at before the list changed around it (see
   * `getOffsetFromTop`).
   */
  offset?: number;
}

export type ScrollModifier =
  | {
      type: 'item-location';
      location: ItemLocation;
      /**
       * Drop the measured row heights before scrolling. Cached heights are
       * keyed by index, so they stay valid only while every index still holds
       * the same row: fine for a pure append, wrong the moment rows are removed
       * or re-inserted. `react-virtuoso` exposes no way to purge them, so this
       * remounts the list instead.
       */
      purgeItemSizes?: boolean;
    }
  | { type: 'auto-scroll-to-bottom'; autoScroll?: 'auto' | 'smooth' | false }
  | {
      /**
       * Swap the rows in place — no scroll, no remount — and then see to it
       * that one row is still where it was. For changes confined to the rows
       * below `index`: everything above keeps its place and its measured
       * height, so nothing *should* move. But while rows at the very end of
       * the list are being replaced the list is momentarily shorter, the
       * browser clamps the scroll offset to fit, and the offset stays clamped
       * after the list has grown back.
       */
      type: 'hold-item';
      /** The row to hold, as an index into the new data. */
      index: number;
      /** Where it sits now: pixels from the top of the viewport to its top. */
      top: number;
    };

export interface DataWithScrollModifier<T> {
  data: T[];
  scrollModifier?: ScrollModifier;
}

export interface MessageListDataMethods<T> {
  /** The items currently mounted in the viewport, top to bottom. */
  getCurrentlyRendered: () => T[];
  /**
   * How far below the top of the viewport the row of a mounted item starts,
   * in pixels — negative when it starts above it. Null if no row is mounted
   * for a matching item, which is the case for anything well off screen.
   */
  getOffsetFromTop: (matches: (item: T) => boolean) => number | null;
}

export interface VirtuosoMessageListMethods<T = unknown, C = unknown> {
  scrollToItem: (location: ItemLocation) => void;
  data: MessageListDataMethods<T>;
  /**
   * Whether the user is following the end of the list rather than reading
   * back: either the list reports the viewport resting there, or it was sent
   * to the end and the user hasn't scrolled since. The second half matters
   * while rows are pouring in — the viewport is then momentarily *not* at the
   * end, and asking the list alone would answer "no" about someone who never
   * left.
   */
  isAtBottom: () => boolean;
  /** Retained for API parity with the commercial component. */
  context?: C;
}

export interface VirtuosoMessageListProps<T, C = unknown> {
  data?: DataWithScrollModifier<T> | null;
  context?: C;
  /** Where to sit when the list first mounts with data. */
  initialLocation?: ItemLocation;
  computeItemKey?: (params: { data: T; index: number; context: C }) => Key;
  ItemContent?: ComponentType<{ data: T; index: number; context: C }>;
  Header?: ComponentType<{ context: C }>;
  Footer?: ComponentType<{ context: C }>;
  className?: string;
  style?: CSSProperties;
  /** Told whenever the viewport comes to rest at the end of the list or leaves it. */
  onAtBottomChange?: (atBottom: boolean) => void;
}

const EMPTY: unknown[] = [];

/**
 * How many animation frames a `hold-item` keeps checking its row. The list
 * renders the new rows, measures them, and re-renders with what it learned;
 * that takes a handful of frames to come to rest.
 */
const HOLD_ITEM_FRAMES = 12;

/** What the user does to a list to move it, or to say they are busy in it. */
const USER_SCROLL_EVENTS = [
  'wheel',
  'touchmove',
  'pointerdown',
  'keydown',
] as const;

const isEnd = (location: ItemLocation | undefined) =>
  location?.index === 'LAST' && location.align === 'end';

/**
 * Resolve `LAST` and clamp into the list. `react-virtuoso` silently ignores an
 * index it can't find, which reads to the user as the scroll simply not
 * happening — so an index past the end becomes the last row rather than
 * nothing at all.
 */
const resolveIndex = (index: number | 'LAST', count: number): number => {
  if (count === 0) return 0;
  if (index === 'LAST') return count - 1;
  return Math.min(Math.max(index, 0), count - 1);
};

const toScrollLocation = (
  location: ItemLocation,
  count: number
): FlatIndexLocationWithAlign => ({
  index: resolveIndex(location.index, count),
  align: location.align === 'start-no-overflow' ? 'start' : location.align,
  behavior: location.behavior,
  offset: location.offset,
});

function MessageList<T, C>(
  props: VirtuosoMessageListProps<T, C>,
  ref: Ref<VirtuosoMessageListMethods<T, C>>
) {
  const {
    data,
    context,
    initialLocation,
    computeItemKey,
    ItemContent,
    Header,
    Footer,
    className,
    style,
    onAtBottomChange,
  } = props;

  const virtuosoRef = useRef<VirtuosoHandle | null>(null);
  /**
   * The last range Virtuoso reported, together with the items it was reported
   * for. A range is only meaningful against the list it described: the data
   * can change (a collapse, a backfill) before Virtuoso reports again, and
   * slicing the *new* items with the *old* indices would confidently name
   * rows that were never on screen. Keeping the pair means
   * `getCurrentlyRendered` always answers "what did the user last see" —
   * which is exactly what the anchoring call sites need, even mid-update.
   */
  const renderedRef = useRef<{ range: ListRange; items: T[] } | null>(null);

  const items = (data?.data ?? EMPTY) as T[];
  const itemsRef = useRef(items);
  itemsRef.current = items;

  const modifierRef = useRef(data?.scrollModifier);
  modifierRef.current = data?.scrollModifier;

  const contextRef = useRef(context);
  contextRef.current = context;

  /**
   * Which mount of the underlying list we're on, and where that mount should
   * land. Bumping `generation` remounts `Virtuoso`, which is how
   * `purgeItemSizes` is implemented — see the data effect below.
   */
  const [mount, setMount] = useState<{
    generation: number;
    location?: ItemLocation;
  }>(() => ({ generation: 0, location: initialLocation }));

  // Render props are frequently defined inline at the call sites, so hold them
  // in refs and hand Virtuoso stable identities — otherwise every parent render
  // remounts the header, footer and every row.
  const itemContentRef = useRef(ItemContent);
  itemContentRef.current = ItemContent;
  const computeItemKeyRef = useRef(computeItemKey);
  computeItemKeyRef.current = computeItemKey;
  const headerRef = useRef(Header);
  headerRef.current = Header;
  const footerRef = useRef(Footer);
  footerRef.current = Footer;

  const itemContent = useCallback((index: number, item: T, ctx: C) => {
    const Content = itemContentRef.current;
    return Content ? <Content data={item} index={index} context={ctx} /> : null;
  }, []);

  const itemKey = useCallback((index: number, item: T, ctx: C) => {
    const compute = computeItemKeyRef.current;
    return compute ? compute({ data: item, index, context: ctx }) : index;
  }, []);

  const components = useMemo(
    () => ({
      Header: ({ context: ctx }: { context?: C }) => {
        const Component = headerRef.current;
        return Component ? <Component context={ctx as C} /> : null;
      },
      Footer: ({ context: ctx }: { context?: C }) => {
        const Component = footerRef.current;
        return Component ? <Component context={ctx as C} /> : null;
      },
    }),
    []
  );

  /**
   * Set when the list is sent to its end, cleared by the first thing the user
   * does to it. While set, the user counts as following the end even if the
   * list hasn't caught up with rows that have just arrived.
   */
  const pinnedToEndRef = useRef(isEnd(initialLocation));

  const followOutput = useCallback(
    (isAtBottom: boolean): 'auto' | 'smooth' | false => {
      const modifier = modifierRef.current;
      const following = isAtBottom || pinnedToEndRef.current;
      if (!following || modifier?.type !== 'auto-scroll-to-bottom')
        return false;
      if (modifier.autoScroll === false) return false;
      return modifier.autoScroll === 'auto' ? 'auto' : 'smooth';
    },
    []
  );

  const rangeChanged = useCallback((range: ListRange) => {
    renderedRef.current = { range, items: itemsRef.current };
  }, []);

  const scrollerElementRef = useRef<HTMLElement | null>(null);
  const unpinFromEnd = useCallback(() => {
    pinnedToEndRef.current = false;
  }, []);
  const scrollerRef = useCallback(
    (element: HTMLElement | Window | null) => {
      for (const type of USER_SCROLL_EVENTS) {
        scrollerElementRef.current?.removeEventListener(type, unpinFromEnd);
      }
      scrollerElementRef.current =
        element instanceof HTMLElement ? element : null;
      for (const type of USER_SCROLL_EVENTS) {
        scrollerElementRef.current?.addEventListener(type, unpinFromEnd, {
          passive: true,
        });
      }
    },
    [unpinFromEnd]
  );

  const atBottomRef = useRef(true);
  const onAtBottomChangeRef = useRef(onAtBottomChange);
  onAtBottomChangeRef.current = onAtBottomChange;
  const atBottomStateChange = useCallback((atBottom: boolean) => {
    atBottomRef.current = atBottom;
    onAtBottomChangeRef.current?.(atBottom);
  }, []);

  /** Item keys of the list we last handed over, to spot a pure append. */
  const renderedKeysRef = useRef<Key[]>([]);
  const keysFor = useCallback((list: T[]): Key[] => {
    const compute = computeItemKeyRef.current;
    return list.map((item, index) =>
      compute
        ? compute({ data: item, index, context: contextRef.current as C })
        : index
    );
  }, []);

  // `hold-item`: put the row back if swapping the rows moved it. Checked before
  // the browser paints, and again over the next few frames while the list
  // measures the new rows and settles; abandoned the moment the user scrolls.
  useLayoutEffect(() => {
    const modifier = data?.scrollModifier;
    if (modifier?.type !== 'hold-item') return;
    const scroller = scrollerElementRef.current;
    if (!scroller) return;
    const { index, top } = modifier;

    let frame = 0;
    let remaining = HOLD_ITEM_FRAMES;
    const release = () => {
      remaining = 0;
      cancelAnimationFrame(frame);
    };
    const hold = () => {
      const row = scroller.querySelector(`[data-item-index="${index}"]`);
      if (row) {
        const drift =
          row.getBoundingClientRect().top -
          scroller.getBoundingClientRect().top -
          top;
        // A list that really did get shorter can't scroll the row back up to
        // where it was; the browser ignores the excess and the row rests at
        // the end, which is where it belongs.
        if (Math.abs(drift) > 1) scroller.scrollTop += drift;
      } else {
        // Thrown far enough that the row isn't mounted. The rows above it are
        // untouched, so their measured heights still locate it.
        virtuosoRef.current?.scrollToIndex({
          index,
          align: 'start',
          offset: -top,
        });
      }
      if (--remaining > 0) frame = requestAnimationFrame(hold);
    };
    hold();

    for (const type of USER_SCROLL_EVENTS) {
      scroller.addEventListener(type, release, { passive: true });
    }
    return () => {
      release();
      for (const type of USER_SCROLL_EVENTS) {
        scroller.removeEventListener(type, release);
      }
    };
  }, [data]);

  // Apply `item-location` modifiers imperatively. The mount case is covered by
  // `initialTopMostItemIndex`, which lands without a visible scroll.
  const appliedRef = useRef<DataWithScrollModifier<T> | null | undefined>(null);
  useEffect(() => {
    const previous = appliedRef.current;
    appliedRef.current = data;
    const previousKeys = renderedKeysRef.current;
    const keys = data ? keysFor(data.data) : [];
    renderedKeysRef.current = keys;

    if (!data || data === previous) return;
    if (!previous) return; // first data after mount / reset
    const modifier = data.scrollModifier;
    if (modifier?.type !== 'item-location') return;
    const location = modifier.location;
    pinnedToEndRef.current = isEnd(location);

    // Cached heights are indexed, so they survive a pure append — streaming
    // output, or a backfill onto the end — and nothing else. Once rows are
    // removed or re-inserted (a collapse, an expand) every height from the
    // insertion point on describes a row that has moved, and an offset computed
    // from them puts the viewport past the real content: blank space, or no
    // visible change at all.
    const appendOnly =
      keys.length >= previousKeys.length &&
      previousKeys.every((k, i) => k === keys[i]);

    if (modifier.purgeItemSizes && !appendOnly) {
      // `react-virtuoso` can't be told to forget what it measured, so remount
      // it: a fresh list has nothing stale to compute from, and
      // `initialTopMostItemIndex` lands the target as part of that first render
      // rather than as a scroll afterwards. The last reported range survives
      // the remount: it is pinned to the items it described, and until the
      // fresh mount reports, those rows remain the best answer to "what was
      // the user looking at".
      setMount((m) => ({ generation: m.generation + 1, location }));
      return;
    }

    const frame = requestAnimationFrame(() => {
      virtuosoRef.current?.scrollToIndex(
        toScrollLocation(location, itemsRef.current.length)
      );
    });
    return () => cancelAnimationFrame(frame);
  }, [data, keysFor]);

  useImperativeHandle(
    ref,
    () => ({
      scrollToItem: (location: ItemLocation) => {
        virtuosoRef.current?.scrollToIndex(
          toScrollLocation(location, itemsRef.current.length)
        );
      },
      data: {
        getCurrentlyRendered: () => {
          const rendered = renderedRef.current;
          if (!rendered) return [];
          const { range, items } = rendered;
          return items.slice(range.startIndex, range.endIndex + 1);
        },
        getOffsetFromTop: (matches) => {
          const scroller = scrollerElementRef.current;
          if (!scroller) return null;
          const index = itemsRef.current.findIndex(matches);
          if (index < 0) return null;
          const row = scroller.querySelector(`[data-item-index="${index}"]`);
          if (!row) return null;
          return (
            row.getBoundingClientRect().top -
            scroller.getBoundingClientRect().top
          );
        },
      },
      isAtBottom: () => pinnedToEndRef.current || atBottomRef.current,
    }),
    []
  );

  if (!data) {
    return <div className={className} style={style} />;
  }

  return (
    <Virtuoso<T, C>
      // Remounts on a purge, dropping every height measured for the old list.
      key={mount.generation}
      ref={virtuosoRef}
      className={className}
      style={style}
      data={items}
      context={context as C}
      initialTopMostItemIndex={
        mount.location
          ? toScrollLocation(mount.location, items.length)
          : undefined
      }
      computeItemKey={itemKey}
      itemContent={itemContent}
      components={components}
      followOutput={followOutput}
      rangeChanged={rangeChanged}
      scrollerRef={scrollerRef}
      atBottomStateChange={atBottomStateChange}
      atBottomThreshold={64}
    />
  );
}

export const VirtuosoMessageList = forwardRef(MessageList) as <T, C = unknown>(
  props: VirtuosoMessageListProps<T, C> & {
    ref?: Ref<VirtuosoMessageListMethods<T, C>>;
  }
) => ReactElement;
