import {
  DataWithScrollModifier,
  ScrollModifier,
  VirtuosoMessageList,
  VirtuosoMessageListMethods,
  VirtuosoMessageListProps,
} from '@/lib/MessageList';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import DisplayConversationEntry from '../NormalizedConversation/DisplayConversationEntry';
import { TurnEnd } from '../NormalizedConversation/TurnTiming';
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
import { TurnCollapseProvider } from '@/contexts/TurnCollapseContext';
import { useTurnCollapseStore } from '@/stores/useTurnCollapseStore';
import {
  buildConversationView,
  firstChangedRow,
  hasCollapsibleTurns,
  turnKeyOf,
  type ConversationView,
  type TurnView,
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

// The same follow, without the animation: for rows that arrive while history
// is still loading, where a smooth scroll would be chasing a moving target.
const StayAtBottom: ScrollModifier = {
  type: 'auto-scroll-to-bottom',
  autoScroll: 'auto',
};

/** What the list is showing: its rows, and the turns as rendered in them. */
interface Shown {
  list: DataWithScrollModifier<PatchTypeWithKey>;
  turns: Map<string, TurnView>;
  turnEnds: Map<string, string>;
}

const ItemContent: VirtuosoMessageListProps<
  PatchTypeWithKey,
  MessageListContext
>['ItemContent'] = ({ data, context }) => {
  return (
    <>
      <EntryContent data={data} context={context} />
      <TurnEnd rowKey={data.patchKey} />
    </>
  );
};

const EntryContent = ({
  data,
  context,
}: {
  data: PatchTypeWithKey;
  context: MessageListContext | undefined;
}) => {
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
  const [shown, setShown] = useState<Shown | null>(null);
  const [loading, setLoading] = useState(true);
  // Mirrors `loading` for the stream callback, which can run several times
  // between renders and must not act on the value an older render captured.
  const loadingRef = useRef(true);
  const { setEntries, reset } = useEntries();
  const messageListRef = useRef<VirtuosoMessageListMethods<
    PatchTypeWithKey,
    MessageListContext
  > | null>(null);

  const attemptId = attempt.id;
  const revision = useTurnCollapseStore((s) => s.revision);
  // The unfiltered entries, so a collapse toggle can re-filter without waiting
  // for the next stream update.
  const rawEntriesRef = useRef<PatchTypeWithKey[]>([]);
  // The filtered list the message list is currently showing, so we can tell
  // what a new emission changes about it.
  const shownRef = useRef<PatchTypeWithKey[]>([]);
  // False once this list is gone. The history hook's loaders are asynchronous
  // and can still call back afterwards; by then the collapse store belongs to
  // another conversation.
  const aliveRef = useRef(false);

  // Rows and turns are published together, from one view of the entries, so
  // the toggles the rows render can never disagree with the rows themselves.
  const publish = useCallback(
    (view: ConversationView, scrollModifier?: ScrollModifier) => {
      shownRef.current = view.data;
      setShown({
        list: { data: view.data, scrollModifier },
        turns: view.turns,
        turnEnds: view.turnEnds,
      });
      useTurnCollapseStore.getState().describe(attemptId, {
        hasTurns: hasCollapsibleTurns(view),
        lastTurnKey: view.lastTurnKey,
      });
    },
    [attemptId]
  );

  // The row to hold on to when the list changes shape: the one at the top of
  // the viewport, or — if that row isn't in `rows`, because it has just been
  // collapsed away — the prompt that owns it, which is always shown.
  const topRowIn = useCallback((rows: PatchTypeWithKey[]): number => {
    const topKey =
      messageListRef.current?.data.getCurrentlyRendered()[0]?.patchKey;
    if (!topKey) return -1;
    const index = rows.findIndex((d) => d.patchKey === topKey);
    if (index >= 0) return index;
    const owner = turnKeyOf(rawEntriesRef.current, topKey);
    return owner ? rows.findIndex((d) => d.patchKey === owner) : -1;
  }, []);

  // Whether swapping in `rows` leaves everything down to the top of the
  // viewport as it was. If so the list can simply be handed the new rows: its
  // scroll offset still points at the same content, and the heights it has
  // measured for the rows above are still theirs. That covers output arriving
  // at the end and — because the prompt being clicked is necessarily on
  // screen — every single-turn toggle, which therefore happens in place,
  // without the list being rebuilt under the cursor.
  //
  // Also true when the list hasn't reported what is on screen yet (it does so
  // asynchronously): with nothing to go by, the rows are swapped without
  // moving rather than throwing the viewport somewhere for no reason the user
  // can see.
  const holdsViewport = useCallback(
    (rows: PatchTypeWithKey[]) => {
      const previous = shownRef.current;
      return firstChangedRow(previous, rows) > topRowIn(previous);
    },
    [topRowIn]
  );

  // An in-place swap shouldn't move anything, but have the list make sure of
  // it for the row the user is acting on (or failing that, the top one).
  // Undefined if that row isn't on screen to be measured.
  const holdInPlace = useCallback(
    (
      rows: PatchTypeWithKey[],
      preferKey?: string | null
    ): ScrollModifier | undefined => {
      const list = messageListRef.current;
      const key = preferKey ?? list?.data.getCurrentlyRendered()[0]?.patchKey;
      if (!key) return undefined;
      const index = rows.findIndex((d) => d.patchKey === key);
      const top = list?.data.getOffsetFromTop((d) => d.patchKey === key);
      if (index < 0 || top == null) return undefined;
      return { type: 'hold-item', index, top };
    },
    []
  );

  // For a change that does reach above the viewport — rows added or removed
  // up there — keep the same *content* on screen by pinning a row, at the
  // height it is at now if it is on screen, rather than a scroll offset.
  const anchorOnContent = useCallback(
    (
      rows: PatchTypeWithKey[],
      preferKey?: string | null
    ): ScrollModifier | undefined => {
      let index = preferKey
        ? rows.findIndex((d) => d.patchKey === preferKey)
        : -1;
      if (index < 0) index = topRowIn(rows);
      if (index < 0) return undefined;
      const key = rows[index].patchKey;
      const top = messageListRef.current?.data.getOffsetFromTop(
        (d) => d.patchKey === key
      );
      return {
        type: 'item-location',
        // 'start-no-overflow' instead of 'start': collapsing can shorten the
        // list below the anchor to less than a viewport, and plain 'start'
        // happily scrolls past the end into empty space.
        location: {
          index,
          align: 'start-no-overflow',
          ...(top != null && { offset: -top }),
        },
        // Rows were added or removed, so the heights the list measured no
        // longer line up with them; offsets computed from those land items
        // off-screen.
        purgeItemSizes: true,
      };
    },
    [topRowIn]
  );

  // Where to sit after a stream update. Output arriving at the end is
  // followed, if the user is down there to see it. A change that reaches the
  // rows at or above the viewport — history backfilling in (it loads
  // newest-first, so it *prepends*), or the previous turn folding up as a new
  // prompt arrives — would otherwise leave the list at the same scroll offset
  // over different content, so there the view is re-pinned: to the end if
  // that's where the user was, else to the rows they were reading.
  const scrollForUpdate = useCallback(
    (
      rows: PatchTypeWithKey[],
      addType: AddEntryType
    ): ScrollModifier | undefined => {
      const follow =
        addType === 'running' || addType === 'plan'
          ? AutoScrollToBottom
          : StayAtBottom;
      if (holdsViewport(rows)) return follow;
      if (messageListRef.current?.isAtBottom()) {
        return JumpToBottomScrollModifier;
      }
      return anchorOnContent(rows) ?? follow;
    },
    [anchorOnContent, holdsViewport]
  );

  useEffect(() => {
    aliveRef.current = true;
    loadingRef.current = true;
    setLoading(true);
    setShown(null);
    rawEntriesRef.current = [];
    shownRef.current = [];
    useTurnCollapseStore.getState().reset(attemptId);
    reset();
    return () => {
      aliveRef.current = false;
      useTurnCollapseStore.getState().release(attemptId);
    };
  }, [attemptId, reset]);

  const onEntriesUpdated = (
    newEntries: PatchTypeWithKey[],
    addType: AddEntryType,
    newLoading: boolean
  ) => {
    if (!aliveRef.current) return;
    rawEntriesRef.current = newEntries;
    // Read the policy straight from the store — not through React state — so
    // a toggle that landed a moment ago is honoured even if we haven't
    // re-rendered yet.
    const view = buildConversationView(
      newEntries,
      useTurnCollapseStore.getState()
    );

    // While the first payload is still arriving, land at the end.
    publish(
      view,
      loadingRef.current
        ? InitialDataScrollModifier
        : scrollForUpdate(view.data, addType)
    );
    setEntries(newEntries);

    if (loadingRef.current) {
      loadingRef.current = newLoading;
      setLoading(newLoading);
    }
  };

  useConversationHistory({ attempt, onEntriesUpdated });

  // Re-filter when the user collapses or expands something, keeping the
  // viewport on the same content so the prompt they clicked doesn't jump away.
  useEffect(() => {
    if (revision === 0) return;
    const entries = rawEntriesRef.current;
    if (entries.length === 0) return;
    const policy = useTurnCollapseStore.getState();
    if (policy.ownerId !== attemptId) return;

    const view = buildConversationView(entries, policy);
    publish(
      view,
      holdsViewport(view.data)
        ? holdInPlace(view.data, policy.anchorKey)
        : anchorOnContent(view.data, policy.anchorKey)
    );
  }, [
    revision,
    attemptId,
    publish,
    holdsViewport,
    holdInPlace,
    anchorOnContent,
  ]);

  const messageListContext = useMemo(
    () => ({ attempt, task }),
    [attempt, task]
  );

  const conversationScroll = useConversationScroll();
  const registerScrollToBottom = conversationScroll?.registerScrollToBottom;
  const reportAtBottom = conversationScroll?.reportAtBottom;

  const scrollToBottom = useCallback(() => {
    messageListRef.current?.scrollToItem({
      index: 'LAST',
      align: 'end',
      behavior: 'auto',
    });
    setShown((prev) =>
      prev
        ? {
            ...prev,
            list: {
              data: prev.list.data,
              scrollModifier: JumpToBottomScrollModifier,
            },
          }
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
      <TurnCollapseProvider turns={shown?.turns} turnEnds={shown?.turnEnds}>
        <VirtuosoMessageList<PatchTypeWithKey, MessageListContext>
          ref={messageListRef}
          className="flex-1"
          onAtBottomChange={reportAtBottom}
          data={shown?.list ?? null}
          initialLocation={INITIAL_TOP_ITEM}
          context={messageListContext}
          computeItemKey={computeItemKey}
          ItemContent={ItemContent}
          Header={() => <div className="h-2"></div>}
          Footer={() => <div className="h-2"></div>}
        />
      </TurnCollapseProvider>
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
