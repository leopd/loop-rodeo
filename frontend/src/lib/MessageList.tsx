/**
 * A drop-in replacement for `@virtuoso.dev/message-list`, built on the
 * MIT-licensed `react-virtuoso`.
 *
 * The upstream message list is a commercial component: without a license key it
 * refuses to render on anything but `localhost`, which breaks the app when it's
 * served over Tailscale or any other non-local host. This shim keeps the same
 * API surface (`data` + `ScrollModifier`, `ItemContent`, `computeItemKey`,
 * `scrollToItem`, `data.getCurrentlyRendered`) so the call sites read the same,
 * and maps it onto the free `Virtuoso` list.
 *
 * Known differences from the commercial component:
 * - `purgeItemSizes` is a no-op; we re-issue an explicit scroll instead.
 * - Auto-scroll follows appended *items*. An item that grows taller in place
 *   (a streaming message) doesn't re-trigger the follow.
 */
import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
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
   * `start-no-overflow` exists for parity with the commercial API; a real
   * scroll container can't overshoot its end, so it behaves like `start`.
   */
  align?: 'start' | 'center' | 'end' | 'start-no-overflow';
  behavior?: 'auto' | 'smooth';
}

export type ScrollModifier =
  | {
      type: 'item-location';
      location: ItemLocation;
      /** Accepted for API parity; `react-virtuoso` re-measures on its own. */
      purgeItemSizes?: boolean;
    }
  | { type: 'auto-scroll-to-bottom'; autoScroll?: 'auto' | 'smooth' | false };

export interface DataWithScrollModifier<T> {
  data: T[];
  scrollModifier?: ScrollModifier;
}

export interface MessageListDataMethods<T> {
  /** The items currently mounted in the viewport, top to bottom. */
  getCurrentlyRendered: () => T[];
}

export interface VirtuosoMessageListMethods<T = unknown, C = unknown> {
  scrollToItem: (location: ItemLocation) => void;
  data: MessageListDataMethods<T>;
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
}

const EMPTY: unknown[] = [];

const toScrollLocation = (
  location: ItemLocation
): FlatIndexLocationWithAlign => ({
  index: location.index,
  align: location.align === 'start-no-overflow' ? 'start' : location.align,
  behavior: location.behavior,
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
  } = props;

  const virtuosoRef = useRef<VirtuosoHandle | null>(null);
  const rangeRef = useRef<ListRange | null>(null);

  const items = (data?.data ?? EMPTY) as T[];
  const itemsRef = useRef(items);
  itemsRef.current = items;

  const modifierRef = useRef(data?.scrollModifier);
  modifierRef.current = data?.scrollModifier;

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

  // Only honoured on mount, so freeze it.
  const initialLocationRef = useRef(initialLocation);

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

  const followOutput = useCallback(
    (isAtBottom: boolean): 'auto' | 'smooth' | false => {
      const modifier = modifierRef.current;
      if (!isAtBottom || modifier?.type !== 'auto-scroll-to-bottom')
        return false;
      if (modifier.autoScroll === false) return false;
      return modifier.autoScroll === 'auto' ? 'auto' : 'smooth';
    },
    []
  );

  const rangeChanged = useCallback((range: ListRange) => {
    rangeRef.current = range;
  }, []);

  // Apply `item-location` modifiers imperatively. The mount case is covered by
  // `initialTopMostItemIndex`, which lands without a visible scroll.
  const appliedRef = useRef<DataWithScrollModifier<T> | null | undefined>(null);
  useEffect(() => {
    const previous = appliedRef.current;
    appliedRef.current = data;
    if (!data || data === previous) return;
    if (!previous) return; // first data after mount / reset
    const modifier = data.scrollModifier;
    if (modifier?.type !== 'item-location') return;
    const location = modifier.location;
    const frame = requestAnimationFrame(() => {
      virtuosoRef.current?.scrollToIndex(toScrollLocation(location));
    });
    return () => cancelAnimationFrame(frame);
  }, [data]);

  useImperativeHandle(
    ref,
    () => ({
      scrollToItem: (location: ItemLocation) => {
        virtuosoRef.current?.scrollToIndex(toScrollLocation(location));
      },
      data: {
        getCurrentlyRendered: () => {
          const range = rangeRef.current;
          const current = itemsRef.current;
          if (!range || current.length === 0) return [];
          return current.slice(range.startIndex, range.endIndex + 1);
        },
      },
    }),
    []
  );

  if (!data) {
    return <div className={className} style={style} />;
  }

  return (
    <Virtuoso<T, C>
      ref={virtuosoRef}
      className={className}
      style={style}
      data={items}
      context={context as C}
      initialTopMostItemIndex={
        initialLocationRef.current
          ? toScrollLocation(initialLocationRef.current)
          : undefined
      }
      computeItemKey={itemKey}
      itemContent={itemContent}
      components={components}
      followOutput={followOutput}
      rangeChanged={rangeChanged}
      atBottomThreshold={64}
    />
  );
}

export const VirtuosoMessageList = forwardRef(MessageList) as <T, C = unknown>(
  props: VirtuosoMessageListProps<T, C> & {
    ref?: Ref<VirtuosoMessageListMethods<T, C>>;
  }
) => ReactElement;
