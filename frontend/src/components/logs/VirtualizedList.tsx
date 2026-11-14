import {
  DataWithScrollModifier,
  ScrollModifier,
  VirtuosoMessageList,
  VirtuosoMessageListMethods,
  VirtuosoMessageListProps,
} from '@/lib/MessageList';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import DisplayConversationEntry from '../NormalizedConversation/DisplayConversationEntry';
import { useEntries } from '@/contexts/EntriesContext';
import {
  AddEntryType,
  PatchTypeWithKey,
  useConversationHistory,
} from '@/hooks/useConversationHistory';
import { Loader2 } from 'lucide-react';
import { TaskWithAttemptStatus } from 'shared/types';
import type { WorkspaceWithSession } from '@/types/attempt';
import { ApprovalFormProvider } from '@/contexts/ApprovalFormContext';
import { useConversationScroll } from '@/contexts/ConversationScrollContext';
import { useTurnCollapseStore } from '@/stores/useTurnCollapseStore';
import {
  computeTurns,
  filterEntries,
  turnKeyOf,
} from '@/lib/conversationTurns';

interface VirtualizedListProps {
  attempt: WorkspaceWithSession;
  task?: TaskWithAttemptStatus;
}

interface MessageListContext {
  attempt: WorkspaceWithSession;
  task?: TaskWithAttemptStatus;
}

const INITIAL_TOP_ITEM = { index: 'LAST' as const, align: 'end' as const };

const InitialDataScrollModifier: ScrollModifier = {
  type: 'item-location',
  location: INITIAL_TOP_ITEM,
  purgeItemSizes: true,
};

// Jumps straight to the last entry, discarding measured item sizes so the list
// doesn't have to walk (and re-measure) its way down through a long history.
const JumpToBottomScrollModifier: ScrollModifier = {
  type: 'item-location',
  location: { index: 'LAST', align: 'end', behavior: 'auto' },
  purgeItemSizes: true,
};

const AutoScrollToBottom: ScrollModifier = {
  type: 'auto-scroll-to-bottom',
  autoScroll: 'smooth',
};

const ItemContent: VirtuosoMessageListProps<
  PatchTypeWithKey,
  MessageListContext
>['ItemContent'] = ({ data, context }) => {
  const attempt = context?.attempt;
  const task = context?.task;

  if (data.type === 'STDOUT') {
    return <p>{data.content}</p>;
  }
  if (data.type === 'STDERR') {
    return <p>{data.content}</p>;
  }
  if (data.type === 'NORMALIZED_ENTRY' && attempt) {
    return (
      <DisplayConversationEntry
        expansionKey={data.patchKey}
        entry={data.content}
        executionProcessId={data.executionProcessId}
        taskAttempt={attempt}
        task={task}
      />
    );
  }

  return null;
};

const computeItemKey: VirtuosoMessageListProps<
  PatchTypeWithKey,
  MessageListContext
>['computeItemKey'] = ({ data }) => `l-${data.patchKey}`;

const VirtualizedList = ({ attempt, task }: VirtualizedListProps) => {
  const [channelData, setChannelData] =
    useState<DataWithScrollModifier<PatchTypeWithKey> | null>(null);
  const [loading, setLoading] = useState(true);
  const { setEntries, reset } = useEntries();
  const messageListRef = useRef<VirtuosoMessageListMethods<
    PatchTypeWithKey,
    MessageListContext
  > | null>(null);

  // Turn collapse state. `channelData` holds the *filtered* list; the unfiltered
  // entries are kept in a ref so a collapse toggle can re-filter without waiting
  // for the next stream update.
  const collapsed = useTurnCollapseStore((s) => s.collapsed);
  const revision = useTurnCollapseStore((s) => s.revision);
  const anchorKey = useTurnCollapseStore((s) => s.anchorKey);
  const setTurns = useTurnCollapseStore((s) => s.setTurns);
  const resetTurns = useTurnCollapseStore((s) => s.reset);
  const rawEntriesRef = useRef<PatchTypeWithKey[]>([]);

  // The filtered list the message list is currently showing, so we can tell
  // where an item used to sit when a new emission moves it.
  const shownRef = useRef<PatchTypeWithKey[]>([]);
  const show = useCallback(
    (data: PatchTypeWithKey[], scrollModifier?: ScrollModifier) => {
      shownRef.current = data;
      setChannelData({ data, scrollModifier });
    },
    []
  );

  // History is loaded newest-first, so a backfill *prepends* older entries
  // above whatever is on screen. Virtuoso keeps its scroll offset, which means
  // the inserted rows push the conversation down and the viewport ends up
  // somewhere near the top of the freshly arrived history — the position the
  // user never asked for. Re-anchor on the row that was top-most so the same
  // content stays put, whether that's the end of the conversation (the common
  // case, right after opening) or wherever they scrolled to while it loaded.
  const anchorToViewport = useCallback(
    (data: PatchTypeWithKey[]): ScrollModifier | undefined => {
      const topKey =
        messageListRef.current?.data.getCurrentlyRendered()[0]?.patchKey;
      if (!topKey) return undefined;
      const index = data.findIndex((d) => d.patchKey === topKey);
      if (index < 0) return undefined;
      const previous = shownRef.current.findIndex((d) => d.patchKey === topKey);
      // Nothing was inserted above the viewport — leave it completely alone
      // rather than re-issuing a scroll that could interrupt a smooth one.
      if (index === previous) return undefined;
      return {
        type: 'item-location',
        // 'start-no-overflow' for the same reason as the collapse path: never
        // scroll past the end of the list.
        location: { index, align: 'start-no-overflow' },
        purgeItemSizes: true,
      };
    },
    []
  );

  useEffect(() => {
    setLoading(true);
    setChannelData(null);
    rawEntriesRef.current = [];
    shownRef.current = [];
    resetTurns();
    reset();
  }, [attempt.id, reset, resetTurns]);

  const onEntriesUpdated = (
    newEntries: PatchTypeWithKey[],
    addType: AddEntryType,
    newLoading: boolean
  ) => {
    rawEntriesRef.current = newEntries;
    // Register the turns first: a backfill can introduce turns that the store
    // decides to start collapsed (collapse-all was pressed while they were
    // still loading), and this emission must already filter them out. Reading
    // the store directly — not through React state — also means a toggle that
    // landed a moment ago is honoured even if we haven't re-rendered yet.
    setTurns(computeTurns(newEntries));
    const data = filterEntries(
      newEntries,
      useTurnCollapseStore.getState().collapsed
    );

    // While the first payload is still arriving, land at the end. Afterwards
    // follow output that's actually being produced; anything else (a historic
    // backfill, a status refresh) must hold the viewport still rather than
    // yank it to the bottom — but holding it still means keeping the same
    // *content* on screen, not the same scroll offset.
    let scrollModifier: ScrollModifier | undefined = InitialDataScrollModifier;

    if (!loading) {
      scrollModifier =
        addType === 'running' || addType === 'plan'
          ? AutoScrollToBottom
          : anchorToViewport(data);
    }

    show(data, scrollModifier);
    setEntries(newEntries);

    if (loading) {
      setLoading(newLoading);
    }
  };

  useConversationHistory({ attempt, onEntriesUpdated });

  // Re-filter when a turn is collapsed or expanded, keeping the viewport
  // anchored so the prompt you clicked doesn't jump out from under the cursor.
  useEffect(() => {
    if (revision === 0) return;
    const entries = rawEntriesRef.current;
    if (entries.length === 0) return;

    const data = filterEntries(entries, collapsed);
    const topKey =
      messageListRef.current?.data.getCurrentlyRendered()[0]?.patchKey;
    const anchor = anchorKey ?? topKey;

    let index = anchor ? data.findIndex((d) => d.patchKey === anchor) : -1;
    if (index < 0 && topKey) {
      // The item we were looking at just got collapsed away — fall back to the
      // prompt that owns it, which is always still visible.
      const owner = turnKeyOf(entries, topKey);
      index = owner ? data.findIndex((d) => d.patchKey === owner) : -1;
    }

    show(
      data,
      // No anchor means we genuinely don't know where the user was looking —
      // the list reports its visible range asynchronously, so two quick clicks
      // can leave the range describing the previous, taller list. Re-filter
      // without moving rather than falling back to "scroll to the end", which
      // throws the viewport to the last prompt for no reason the user can see.
      index >= 0
        ? {
            type: 'item-location',
            // 'start-no-overflow' instead of 'start': collapsing can shorten
            // the list below the anchor to less than a viewport, and plain
            // 'start' happily scrolls past the end into empty space.
            location: { index, align: 'start-no-overflow' },
            // Collapsing removes a lot of items at once. Without purging, the
            // list keeps the sizes it measured while expanded and computes
            // offsets from them, so items land off-screen.
            purgeItemSizes: true,
          }
        : undefined
    );
  }, [revision, collapsed, anchorKey, show]);

  const messageListContext = useMemo(
    () => ({ attempt, task }),
    [attempt, task]
  );

  const registerScrollToBottom =
    useConversationScroll()?.registerScrollToBottom;

  const scrollToBottom = useCallback(() => {
    messageListRef.current?.scrollToItem({
      index: 'LAST',
      align: 'end',
      behavior: 'auto',
    });
    setChannelData((prev) =>
      prev
        ? { data: prev.data, scrollModifier: JumpToBottomScrollModifier }
        : prev
    );
  }, []);

  useEffect(() => {
    if (!registerScrollToBottom) return;
    registerScrollToBottom(scrollToBottom);
    return () => registerScrollToBottom(null);
  }, [registerScrollToBottom, scrollToBottom]);

  return (
    <ApprovalFormProvider>
      <VirtuosoMessageList<PatchTypeWithKey, MessageListContext>
        ref={messageListRef}
        className="flex-1"
        data={channelData}
        initialLocation={INITIAL_TOP_ITEM}
        context={messageListContext}
        computeItemKey={computeItemKey}
        ItemContent={ItemContent}
        Header={() => <div className="h-2"></div>}
        Footer={() => <div className="h-2"></div>}
      />
      {loading && (
        <div className="float-left top-0 left-0 w-full h-full bg-primary flex flex-col gap-2 justify-center items-center">
          <Loader2 className="h-8 w-8 animate-spin" />
          <p>Loading History</p>
        </div>
      )}
    </ApprovalFormProvider>
  );
};

export default VirtualizedList;
