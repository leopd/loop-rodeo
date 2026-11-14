import { act, cleanup, render } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { PatchTypeWithKey } from '@/hooks/useConversationHistory';
import { useTurnCollapseStore } from '@/stores/useTurnCollapseStore';
import type { WorkspaceWithSession } from '@/types/attempt';

// The list is a thin layer over the message list: it decides *what* items to
// hand over and *where* to scroll afterwards. So stub the message list and
// assert on the props it receives. (jsdom measures everything as zero-height,
// so a real virtualized list renders no rows anyway.)
const stub = vi.hoisted(() => ({
  props: { current: null as Record<string, any> | null },
  /**
   * What the message list last reported as on screen: a [start, end] index
   * range *together with the items it was reported against*, mirroring the
   * real shim — a range only ever describes the list that produced it.
   */
  rendered: {
    current: null as { range: [number, number]; items: any[] } | null,
  },
  /** Every distinct data payload handed to the list, in order. */
  dataLog: { current: [] as any[] },
  onEntriesUpdated: {
    current: null as
      | ((entries: any[], addType: string, loading: boolean) => void)
      | null,
  },
}));

vi.mock('@/lib/MessageList', async () => {
  const React = await import('react');
  const VirtuosoMessageList = React.forwardRef(function MessageList(
    props: Record<string, any>,
    ref: React.Ref<unknown>
  ) {
    stub.props.current = props;
    const log = stub.dataLog.current;
    if (props.data && log[log.length - 1] !== props.data) {
      log.push(props.data);
    }

    React.useImperativeHandle(ref, () => ({
      scrollToItem: vi.fn(),
      data: {
        // Mirrors the real shim: slices the items the range was reported for,
        // not whatever the list is being handed right now.
        getCurrentlyRendered: () => {
          const rendered = stub.rendered.current;
          if (!rendered) return [];
          return rendered.items.slice(rendered.range[0], rendered.range[1] + 1);
        },
      },
    }));

    return React.createElement('div', { 'data-testid': 'message-list' });
  });
  return { VirtuosoMessageList };
});

vi.mock('@/hooks/useConversationHistory', () => ({
  useConversationHistory: ({ onEntriesUpdated }: any) => {
    stub.onEntriesUpdated.current = onEntriesUpdated;
    return {};
  },
}));

vi.mock('@/contexts/ConversationScrollContext', () => ({
  useConversationScroll: () => undefined,
}));

vi.mock('@/contexts/ApprovalFormContext', async () => {
  const React = await import('react');
  return {
    ApprovalFormProvider: ({ children }: { children: React.ReactNode }) =>
      React.createElement(React.Fragment, null, children),
  };
});

// The real provider memoizes these, and the list's reset effect depends on
// `reset`'s identity — hand back one stable object, as the app does.
vi.mock('@/contexts/EntriesContext', () => {
  const entries = { setEntries: () => {}, reset: () => {} };
  return { useEntries: () => entries };
});

vi.mock('../NormalizedConversation/DisplayConversationEntry', () => ({
  default: () => null,
}));

import VirtualizedList from './VirtualizedList';

const entry = (key: string, type: string): PatchTypeWithKey =>
  ({
    type: 'NORMALIZED_ENTRY',
    patchKey: key,
    executionProcessId: 'p1',
    content: { entry_type: { type }, content: key, timestamp: null },
  }) as unknown as PatchTypeWithKey;

const prompt = (key: string) => entry(key, 'user_message');
const reply = (key: string) => entry(key, 'assistant_message');

/** A `user_question` tool call awaiting an answer. */
const pendingQuestion = (key: string): PatchTypeWithKey =>
  ({
    type: 'NORMALIZED_ENTRY',
    patchKey: key,
    executionProcessId: 'p1',
    content: {
      entry_type: {
        type: 'tool_use',
        tool_name: 'ask_user',
        action_type: {
          action: 'user_question',
          questions: [
            { header: key, question: key, options: [], multi_select: false },
          ],
        },
        status: {
          status: 'pending_approval',
          approval_id: `${key}-id`,
          requested_at: '',
          timeout_at: '',
        },
      },
      content: key,
      timestamp: null,
    },
  }) as unknown as PatchTypeWithKey;

const attempt = { id: 'attempt-1' } as WorkspaceWithSession;

/** Two turns of four replies each, preceded by a setup entry. */
const conversation: PatchTypeWithKey[] = [
  entry('setup', 'assistant_message'),
  prompt('u1'),
  reply('a1'),
  reply('a2'),
  reply('a3'),
  reply('a4'),
  prompt('u2'),
  reply('b1'),
  reply('b2'),
  reply('b3'),
  reply('b4'),
];

const listProps = () => {
  const props = stub.props.current;
  if (!props) throw new Error('message list was never rendered');
  return props;
};

const shownKeys = () =>
  (listProps().data?.data ?? []).map((d: PatchTypeWithKey) => d.patchKey);

const scrollModifier = () => listProps().data?.scrollModifier;

const store = () => useTurnCollapseStore.getState();

const stream = (
  entries: PatchTypeWithKey[],
  addType = 'initial',
  loading = false
) => {
  const push = stub.onEntriesUpdated.current;
  if (!push) throw new Error('useConversationHistory was never called');
  act(() => push(entries, addType, loading));
};

/**
 * Simulate the message list reporting that rows [start..end] of the list it is
 * *currently showing* are on screen. Like the real list, the report pins the
 * range to those items; later data changes don't retroactively move it.
 */
const reportRange = (start: number, end: number) => {
  stub.rendered.current = {
    range: [start, end],
    items: listProps().data?.data ?? [],
  };
};

beforeEach(() => {
  // Vitest runs without globals, so RTL never registers its automatic cleanup.
  // Without this, lists from earlier tests stay mounted, stay subscribed to the
  // collapse store, and overwrite `stub.props` when it changes.
  cleanup();
  stub.props.current = null;
  stub.rendered.current = null;
  stub.dataLog.current = [];
  stub.onEntriesUpdated.current = null;
  act(() => store().reset());
});

describe('VirtualizedList entry plumbing', () => {
  it('hands over no data until entries arrive', () => {
    render(<VirtualizedList attempt={attempt} />);
    expect(listProps().data).toBeNull();
  });

  it('passes every entry through when nothing is collapsed', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    expect(shownKeys()).toEqual(conversation.map((e) => e.patchKey));
  });

  it('registers the conversation turns and their hidden counts', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    expect(store().turns).toEqual([
      { key: 'u1', hiddenCount: 4 },
      { key: 'u2', hiddenCount: 4 },
    ]);
  });
});

describe('collapsing', () => {
  const renderWithConversation = () => {
    const result = render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    return result;
  };

  it('collapse all leaves the prompts and the pre-prompt entries', () => {
    renderWithConversation();

    act(() => store().setAllCollapsed(true));

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2']);
  });

  it('expand all puts everything back', () => {
    renderWithConversation();

    act(() => store().setAllCollapsed(true));
    act(() => store().setAllCollapsed(false));

    expect(shownKeys()).toEqual(conversation.map((e) => e.patchKey));
  });

  it('collapsing one turn leaves the others alone', () => {
    renderWithConversation();

    act(() => store().toggleTurn('u1'));

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2', 'b1', 'b2', 'b3', 'b4']);
  });

  it('round-trips a single turn back to the full list', () => {
    renderWithConversation();
    const before = shownKeys();

    act(() => store().toggleTurn('u2'));
    act(() => store().toggleTurn('u2'));

    expect(shownKeys()).toEqual(before);
  });
});

describe('questions awaiting an answer', () => {
  const blocked = [...conversation, prompt('u3'), reply('c1')];
  const withQuestion = [...blocked, pendingQuestion('q1')];

  it('survives collapse all', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(withQuestion, 'running');

    act(() => store().setAllCollapsed(true));

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2', 'u3', 'q1']);
  });

  it('survives collapsing just the turn that owns it', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(withQuestion, 'running');

    act(() => store().toggleTurn('u3'));

    expect(shownKeys()).toContain('q1');
    expect(shownKeys()).not.toContain('c1');
  });

  it('stays visible when it arrives into an already-collapsed turn', () => {
    // Collapse first, then the agent asks. The question has to appear anyway.
    render(<VirtualizedList attempt={attempt} />);
    stream(blocked, 'running');
    act(() => store().setAllCollapsed(true));

    stream(withQuestion, 'running');

    expect(shownKeys()).toContain('q1');
  });

  it('is not counted as hidden while it is pending', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(withQuestion, 'running');

    // u3 owns c1 and q1, but only c1 can actually be hidden.
    expect(store().turns.find((t) => t.key === 'u3')?.hiddenCount).toBe(1);
  });

  it('promises a hidden count that matches what collapsing removes', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(withQuestion, 'running');
    const before = shownKeys().length;

    const turn = store().turns.find((t) => t.key === 'u3');
    act(() => store().toggleTurn('u3'));

    expect(before - shownKeys().length).toBe(turn?.hiddenCount);
  });
});

describe('scroll anchoring', () => {
  const renderWithConversation = () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    // The list has reported the whole conversation as on screen.
    reportRange(0, conversation.length - 1);
  };

  it('anchors on the toggled prompt, indexed into the filtered list', () => {
    renderWithConversation();

    act(() => store().toggleTurn('u1'));

    // After collapsing u1 the list is [setup, u1, u2, b1..b4], so u1 sits at 1.
    expect(scrollModifier()).toMatchObject({
      type: 'item-location',
      location: { index: 1 },
    });
    expect(shownKeys()[1]).toBe('u1');
  });

  it('anchors on the prompt that owned the entry you were looking at', () => {
    renderWithConversation();
    // Viewport sits on b2/b3, inside u2's response.
    reportRange(8, 9);

    act(() => store().setAllCollapsed(true));

    const index = scrollModifier()?.location?.index;
    expect(shownKeys()[index]).toBe('u2');
  });

  it('keeps the top-most visible prompt in place on collapse all', () => {
    renderWithConversation();
    reportRange(1, 5); // u1 and its replies

    act(() => store().setAllCollapsed(true));

    const index = scrollModifier()?.location?.index;
    expect(shownKeys()[index]).toBe('u1');
  });

  it('anchors the owning prompt even when every reported row was collapsed away', () => {
    renderWithConversation();
    // The viewport sat on b1..b4 — all inside u2's response, none of which
    // survive the collapse. The report stays pinned to those rows, so the
    // list can walk back to the prompt that owned them instead of guessing.
    reportRange(7, 10);

    act(() => store().setAllCollapsed(true));

    const index = scrollModifier()?.location?.index;
    expect(shownKeys()[index]).toBe('u2');
  });

  it('re-anchors the rows you were on when expand-all follows collapse-all quickly', () => {
    // Between two quick clicks the list has not reported a fresh range: the
    // last report still describes the tall expanded list. Because the report
    // is pinned to those rows, the expand can put the exact same content back
    // under the viewport instead of jumping anywhere.
    renderWithConversation();
    reportRange(7, 10); // b1..b4

    act(() => store().setAllCollapsed(true)); // items shrink, no new report
    act(() => store().setAllCollapsed(false));

    const index = scrollModifier()?.location?.index;
    expect(shownKeys()[index]).toBe('b1');
  });

  it('leaves the position alone when it cannot work out an anchor', () => {
    // Nothing ever reported on screen and no toggled turn to fall back on: the
    // honest answer is to re-filter without moving, not to guess.
    renderWithConversation();
    stub.rendered.current = null;

    act(() => store().setAllCollapsed(true));

    expect(scrollModifier()).toBeUndefined();
  });

  it('still anchors on the toggled turn when the range is stale', () => {
    // A single turn toggle carries its own anchor, so a stale range is
    // recoverable: the prompt you clicked is the anchor.
    renderWithConversation();
    reportRange(7, 10);

    act(() => store().setAllCollapsed(true));
    act(() => store().toggleTurn('u2'));

    const index = scrollModifier()?.location?.index;
    expect(shownKeys()[index]).toBe('u2');
  });
});

describe('collapse state across stream updates', () => {
  const renderWithConversation = () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
  };

  it('keeps a turn collapsed when more entries arrive', () => {
    renderWithConversation();
    act(() => store().toggleTurn('u1'));

    stream([...conversation, reply('b5')], 'running');

    expect(shownKeys()).not.toContain('a1');
  });

  it('hides new entries that land inside a collapsed turn', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream([prompt('u1'), reply('a1')]);
    act(() => store().toggleTurn('u1'));

    stream([prompt('u1'), reply('a1'), reply('a2')], 'running');

    expect(shownKeys()).toEqual(['u1']);
  });

  it('shows a prompt sent after collapse all, along with its response', () => {
    renderWithConversation();
    act(() => store().setAllCollapsed(true));

    stream([...conversation, prompt('u3'), reply('c1')], 'running');

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2', 'u3', 'c1']);
  });

  it('does not re-scroll to the end when a background update lands after a collapse', () => {
    renderWithConversation();
    act(() => store().toggleTurn('u1'));

    // A historic backfill for some other process, nothing to do with the
    // viewport. It must not throw away the position the collapse just set.
    stream([...conversation, reply('b5')], 'historic');

    expect(scrollModifier()?.location?.index).not.toBe('LAST');
  });
});

describe('scroll modifiers by update kind', () => {
  it('lands at the end while the first payload is still loading', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation, 'initial', true);

    expect(scrollModifier()).toMatchObject({
      type: 'item-location',
      location: { index: 'LAST' },
    });
  });

  it('follows output that is actively being produced', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    stream([...conversation, reply('b5')], 'running');

    expect(scrollModifier()).toMatchObject({ type: 'auto-scroll-to-bottom' });
  });

  it('leaves the viewport alone for a historic backfill', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    stream([...conversation, reply('b5')], 'historic');

    expect(scrollModifier()).toBeUndefined();
  });

  it('still follows output while a turn is collapsed', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    act(() => store().toggleTurn('u1'));

    stream([...conversation, reply('b5')], 'running');

    expect(scrollModifier()).toMatchObject({ type: 'auto-scroll-to-bottom' });
    expect(shownKeys()).not.toContain('a1');
  });
});

describe('opening a conversation', () => {
  // How `useConversationHistory` actually loads a session: a reset emit, then
  // the tail of the conversation, then — once the remaining processes have been
  // streamed in batches — one `historic` emit carrying the whole history, which
  // *prepends* everything older above what is already on screen.
  const tail = conversation.slice(6); // u2, b1..b4

  const openWithTail = () => {
    render(<VirtualizedList attempt={attempt} />);
    stream([], 'initial', true);
    stream(tail, 'initial', false);
    // The list has settled at the end of the tail.
    reportRange(0, tail.length - 1);
  };

  it('stays at the end of the conversation when the backfill prepends history', () => {
    openWithTail();

    stream(conversation, 'historic');

    // Anchoring the previously top-most item puts the same rows back on screen,
    // so the viewport stays where it was: at the bottom.
    const index = scrollModifier()?.location?.index;
    expect(shownKeys()[index]).toBe('u2');
  });

  it('keeps a mid-conversation viewport when the backfill prepends history', () => {
    openWithTail();
    reportRange(2, 3); // scrolled up to b2/b3 while loading

    stream(conversation, 'historic');

    const index = scrollModifier()?.location?.index;
    expect(shownKeys()[index]).toBe('b2');
  });

  it('does not move when the backfill adds nothing above the viewport', () => {
    openWithTail();

    stream([...tail, reply('b5')], 'historic');

    expect(scrollModifier()).toBeUndefined();
  });
});

describe('hidden count', () => {
  it('matches the number of entries the collapse actually removes', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    const before = shownKeys().length;

    const turn = store().turns.find((t) => t.key === 'u1');
    act(() => store().toggleTurn('u1'));

    expect(before - shownKeys().length).toBe(turn?.hiddenCount);
  });

  it('counts only entries the user can actually see', () => {
    // A token-usage entry renders nothing. It gets filtered out with the rest
    // of the turn, but promising to hide it would overstate the count.
    const withUsage = [
      prompt('u1'),
      reply('a1'),
      entry('tok', 'token_usage_info'),
      reply('a2'),
    ];
    render(<VirtualizedList attempt={attempt} />);
    stream(withUsage);

    expect(store().turns).toEqual([{ key: 'u1', hiddenCount: 2 }]);

    act(() => store().toggleTurn('u1'));
    expect(shownKeys()).toEqual(['u1']);
  });
});

describe('conversations with nothing to collapse', () => {
  it('registers no turns when there are no prompts', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream([
      entry('s1', 'assistant_message'),
      entry('s2', 'assistant_message'),
    ]);

    expect(store().turns).toEqual([]);
    expect(shownKeys()).toEqual(['s1', 's2']);
  });

  it('survives a collapse-all before any entries have arrived', () => {
    render(<VirtualizedList attempt={attempt} />);

    act(() => store().setAllCollapsed(true));

    expect(listProps().data).toBeNull();
  });

  it('keeps a lone prompt visible when collapsed', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream([prompt('u1')]);

    act(() => store().setAllCollapsed(true));

    expect(shownKeys()).toEqual(['u1']);
  });
});

describe('turn counts while an agent is streaming', () => {
  // A follow-up starts as a visible process with no entries yet, then fills in.
  const followUp = (...replies: string[]) => [
    ...conversation,
    prompt('u3'),
    ...replies.map(reply),
  ];

  it('does not blank an earlier turn while a new one is still empty', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    stream(followUp(), 'running');

    expect(store().turns).toEqual([
      { key: 'u1', hiddenCount: 4 },
      { key: 'u2', hiddenCount: 4 },
      { key: 'u3', hiddenCount: 0 },
    ]);
  });

  it('holds every earlier count steady across a whole stream', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    const seen: number[] = [];
    for (const replies of [[], ['c1'], ['c1', 'c2'], ['c1', 'c2', 'c3']]) {
      stream(followUp(...replies), 'running');
      seen.push(store().turns.find((t) => t.key === 'u1')!.hiddenCount);
    }

    expect(seen).toEqual([4, 4, 4, 4]);
  });

  it('keeps a collapsed turn collapsible when an emission omits its entries', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    act(() => store().toggleTurn('u1'));

    // An emission that carries the prompts but not the entries behind them.
    stream([entry('setup', 'assistant_message'), prompt('u1'), prompt('u2')]);

    expect(store().turns.find((t) => t.key === 'u1')?.hiddenCount).toBe(4);
  });

  it('grows the running turn count as its output arrives', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    stream(followUp('c1'), 'running');
    stream(followUp('c1', 'c2'), 'running');

    expect(store().turns.find((t) => t.key === 'u3')?.hiddenCount).toBe(2);
  });
});

describe('collapsing while the history is still loading', () => {
  // Long conversations load tail-first: the user sees (and collapses) the
  // last few turns, and the rest of the history prepends in one `historic`
  // emission seconds later.
  const tail = conversation.slice(6); // u2, b1..b4

  const openWithTail = () => {
    render(<VirtualizedList attempt={attempt} />);
    stream([], 'initial', true);
    stream(tail, 'initial', false);
    reportRange(0, tail.length - 1);
  };

  it('applies collapse-all to turns that backfill in above the known ones', () => {
    openWithTail();
    act(() => store().setAllCollapsed(true));
    expect(shownKeys()).toEqual(['u2']);

    stream(conversation, 'historic');

    // u1 was unknown when the user pressed collapse-all; it has to arrive
    // collapsed, or the button visibly undoes itself as the history loads.
    expect(shownKeys()).toEqual(['setup', 'u1', 'u2']);
  });

  it('leaves backfilled turns expanded when nothing was collapsed', () => {
    openWithTail();

    stream(conversation, 'historic');

    expect(shownKeys()).toEqual(conversation.map((e) => e.patchKey));
  });

  it('expand-all reaches turns that arrived collapsed from the backfill', () => {
    openWithTail();
    act(() => store().setAllCollapsed(true));
    stream(conversation, 'historic');

    act(() => store().setAllCollapsed(false));

    expect(shownKeys()).toEqual(conversation.map((e) => e.patchKey));
  });

  it('keeps collapsing further backfills until the user expands again', () => {
    openWithTail();
    act(() => store().setAllCollapsed(true));

    stream(conversation, 'historic');
    stream([entry('older', 'assistant_message'), ...conversation], 'historic');

    expect(shownKeys()).toEqual(['older', 'setup', 'u1', 'u2']);
  });

  it('still anchors the backfill when no fresh range arrived since a collapse', () => {
    // A collapse remounts the real list, and the remount only reports its
    // range a frame later. If the big historic backfill lands inside that
    // window, the last report — pinned to the rows it described — is still
    // good enough to hold the viewport.
    openWithTail();
    act(() => store().toggleTurn('u2')); // no new report after this

    stream(conversation, 'historic');

    const index = scrollModifier()?.location?.index;
    expect(index).toBeGreaterThanOrEqual(0);
    expect(shownKeys()[index]).toBe('u2');
  });
});

describe('status entries at the tail of a turn', () => {
  // The history hook appends synthetic entries that narrate the attempt's
  // current state: a loading spinner while a process runs, and the
  // next-action bar (the controls for the next follow-up) once it stops.
  const running = [
    ...conversation,
    prompt('u3'),
    reply('c1'),
    entry('spinner', 'loading'),
  ];
  const finished = [...conversation, entry('next', 'next_action')];

  it('keeps the loading spinner visible when the streaming turn is collapsed', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(running, 'running');

    act(() => store().toggleTurn('u3'));

    expect(shownKeys()).toContain('spinner');
    expect(shownKeys()).not.toContain('c1');
  });

  it('keeps the next-action bar visible when the last turn is collapsed', () => {
    // Hiding it would leave no way to send a follow-up — the attempt looks
    // dead for no reason the user can see.
    render(<VirtualizedList attempt={attempt} />);
    stream(finished);

    act(() => store().toggleTurn('u2'));

    expect(shownKeys()).toContain('next');
  });

  it('keeps both through collapse-all', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(running, 'running');

    act(() => store().setAllCollapsed(true));

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2', 'u3', 'spinner']);
  });

  it('does not count them in the hidden count', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(running, 'running');

    expect(store().turns.find((t) => t.key === 'u3')?.hiddenCount).toBe(1);
  });
});

describe('toggles racing stream updates', () => {
  it('never commits a frame showing the collapsed entries after a toggle', () => {
    // A toggle updates the store synchronously; a stream emission can land
    // before React has re-rendered. However the two interleave, no list the
    // message list is actually handed may contain the entries the user just
    // collapsed — a frame of them re-expanded reads as the click not working.
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    const push = stub.onEntriesUpdated.current!;

    const before = stub.dataLog.current.length;
    act(() => {
      store().toggleTurn('u1');
      push([...conversation, reply('b5')], 'running', false);
    });

    const after = stub.dataLog.current.slice(before);
    expect(after.length).toBeGreaterThan(0);
    for (const payload of after) {
      const keys = payload.data.map((d: PatchTypeWithKey) => d.patchKey);
      expect(keys).not.toContain('a1');
    }
  });
});

describe('switching attempts', () => {
  it('clears collapse state so the next conversation starts expanded', () => {
    const { rerender } = render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    act(() => store().setAllCollapsed(true));

    rerender(
      <VirtualizedList attempt={{ id: 'attempt-2' } as WorkspaceWithSession} />
    );

    expect(store().collapsed).toEqual({});
    expect(store().turns).toEqual([]);
    expect(listProps().data).toBeNull();
  });
});
