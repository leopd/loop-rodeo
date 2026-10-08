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
  /** What the message list claims is on screen, as [start, end] indices. */
  range: { current: null as [number, number] | null },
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
    const items: any[] = props.data?.data ?? [];
    const itemsRef = React.useRef(items);
    itemsRef.current = items;

    React.useImperativeHandle(ref, () => ({
      scrollToItem: vi.fn(),
      data: {
        // Mirrors the real shim: it slices the *current* items with the last
        // range the list reported, which is what makes a stale range visible.
        getCurrentlyRendered: () => {
          const range = stub.range.current;
          if (!range) return [];
          return itemsRef.current.slice(range[0], range[1] + 1);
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

beforeEach(() => {
  // Vitest runs without globals, so RTL never registers its automatic cleanup.
  // Without this, lists from earlier tests stay mounted, stay subscribed to the
  // collapse store, and overwrite `stub.props` when it changes.
  cleanup();
  stub.props.current = null;
  stub.onEntriesUpdated.current = null;
  // Default: the whole conversation is on screen.
  stub.range.current = [0, conversation.length - 1];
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
    stub.range.current = [8, 9];

    act(() => store().setAllCollapsed(true));

    const index = scrollModifier()?.location?.index;
    expect(shownKeys()[index]).toBe('u2');
  });

  it('keeps the top-most visible prompt in place on collapse all', () => {
    renderWithConversation();
    stub.range.current = [1, 5]; // u1 and its replies

    act(() => store().setAllCollapsed(true));

    const index = scrollModifier()?.location?.index;
    expect(shownKeys()[index]).toBe('u1');
  });

  it('does not jump to the end when the viewport is past the collapsed list', () => {
    renderWithConversation();
    // A range left over from the taller, expanded list: every index in it is
    // out of bounds once the list collapses down to three rows.
    stub.range.current = [7, 10];

    act(() => store().setAllCollapsed(true));

    const modifier = scrollModifier();
    expect(modifier?.location?.index).not.toBe('LAST');
  });

  it('does not jump to the end on a second toggle before the range catches up', () => {
    // The list reports its visible range asynchronously, so between two quick
    // clicks (collapse all, then expand all) the range still describes the tall
    // expanded list while the items are already the short collapsed one.
    // Slicing one with the other yields nothing, and "nothing visible" must not
    // be read as "scroll to the end".
    renderWithConversation();
    stub.range.current = [7, 10];

    act(() => store().setAllCollapsed(true)); // items shrink to 3, range stale
    act(() => store().setAllCollapsed(false));

    expect(scrollModifier()?.location?.index).not.toBe('LAST');
  });

  it('leaves the position alone when it cannot work out an anchor', () => {
    // Nothing on screen and no toggled turn to fall back on: the honest answer
    // is to re-filter without moving, not to guess.
    renderWithConversation();
    stub.range.current = null;

    act(() => store().setAllCollapsed(true));

    expect(scrollModifier()).toBeUndefined();
  });

  it('still anchors on the toggled turn when the range is stale', () => {
    // A single turn toggle carries its own anchor, so a stale range is
    // recoverable: the prompt you clicked is the anchor.
    renderWithConversation();
    stub.range.current = [7, 10];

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
    stub.range.current = [0, tail.length - 1];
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
    stub.range.current = [2, 3]; // scrolled up to b2/b3 while loading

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
