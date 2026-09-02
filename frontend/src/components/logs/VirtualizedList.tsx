import {
  DataWithScrollModifier,
  ScrollModifier,
  VirtuosoMessageList,
  VirtuosoMessageListLicense,
  VirtuosoMessageListMethods,
  VirtuosoMessageListProps,
} from '@virtuoso.dev/message-list';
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
import {
  useTurnCollapseStore,
  type ConversationTurn,
} from '@/stores/useTurnCollapseStore';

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

const isUserMessage = (entry: PatchTypeWithKey) =>
  entry.type === 'NORMALIZED_ENTRY' &&
  entry.content.entry_type.type === 'user_message';

/** Entries that render nothing, so they shouldn't inflate the hidden count. */
const isInvisible = (entry: PatchTypeWithKey) =>
  entry.type === 'NORMALIZED_ENTRY' &&
  entry.content.entry_type.type === 'token_usage_info';

/**
 * Split the flat entry list into turns: each user message opens a turn that
 * owns every following entry until the next user message. Entries before the
 * first user message (setup script output and friends) belong to no turn and
 * are never collapsible.
 */
const computeTurns = (entries: PatchTypeWithKey[]): ConversationTurn[] => {
  const turns: ConversationTurn[] = [];
  for (const entry of entries) {
    if (isUserMessage(entry)) {
      turns.push({ key: entry.patchKey, hiddenCount: 0 });
    } else if (turns.length > 0 && !isInvisible(entry)) {
      turns[turns.length - 1].hiddenCount++;
    }
  }
  return turns;
};

const filterEntries = (
  entries: PatchTypeWithKey[],
  collapsed: Record<string, boolean>
): PatchTypeWithKey[] => {
  let turnKey: string | null = null;
  return entries.filter((entry) => {
    if (isUserMessage(entry)) {
      turnKey = entry.patchKey;
      return true;
    }
    return !(turnKey && collapsed[turnKey]);
  });
};

/** The user message whose turn owns `key`, or null if it precedes every turn. */
const turnKeyOf = (entries: PatchTypeWithKey[], key: string): string | null => {
  let turnKey: string | null = null;
  for (const entry of entries) {
    if (isUserMessage(entry)) turnKey = entry.patchKey;
    if (entry.patchKey === key) return turnKey;
  }
  return null;
};

const VirtualizedList = ({ attempt, task }: VirtualizedListProps) => {
  const [channelData, setChannelData] =
    useState<DataWithScrollModifier<PatchTypeWithKey> | null>(null);
  const [loading, setLoading] = useState(true);
  const { setEntries, reset } = useEntries();
  const messageListRef = useRef<VirtuosoMessageListMethods | null>(null);

  // Turn collapse state. `channelData` holds the *filtered* list; the unfiltered
  // entries are kept in a ref so a collapse toggle can re-filter without waiting
  // for the next stream update.
  const collapsed = useTurnCollapseStore((s) => s.collapsed);
  const revision = useTurnCollapseStore((s) => s.revision);
  const anchorKey = useTurnCollapseStore((s) => s.anchorKey);
  const setTurns = useTurnCollapseStore((s) => s.setTurns);
  const resetTurns = useTurnCollapseStore((s) => s.reset);
  const rawEntriesRef = useRef<PatchTypeWithKey[]>([]);
  const collapsedRef = useRef(collapsed);
  collapsedRef.current = collapsed;

  useEffect(() => {
    setLoading(true);
    setChannelData(null);
    rawEntriesRef.current = [];
    resetTurns();
    reset();
  }, [attempt.id, reset, resetTurns]);

  const onEntriesUpdated = (
    newEntries: PatchTypeWithKey[],
    addType: AddEntryType,
    newLoading: boolean
  ) => {
    let scrollModifier: ScrollModifier = InitialDataScrollModifier;

    if ((addType === 'running' || addType === 'plan') && !loading) {
      scrollModifier = AutoScrollToBottom;
    }

    rawEntriesRef.current = newEntries;
    setTurns(computeTurns(newEntries));
    setChannelData({
      data: filterEntries(newEntries, collapsedRef.current),
      scrollModifier,
    });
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

    setChannelData({
      data,
      scrollModifier:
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
          : InitialDataScrollModifier,
    });
  }, [revision, collapsed, anchorKey]);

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
      <VirtuosoMessageListLicense
        licenseKey={import.meta.env.VITE_PUBLIC_REACT_VIRTUOSO_LICENSE_KEY}
      >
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
      </VirtuosoMessageListLicense>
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
