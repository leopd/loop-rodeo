import { act, cleanup, render } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { PatchTypeWithKey } from '@/hooks/useConversationHistory';
import { turnKeyOf } from '@/lib/conversationTurns';
import { useTurnCollapseStore } from '@/stores/useTurnCollapseStore';
import type { WorkspaceWithSession } from '@/types/attempt';

// The list is a thin layer over the message list: it decides *what* rows to
// hand over, what each prompt's toggle says, and *where* to scroll afterwards.
// So stub the message list — jsdom measures everything as zero-height, and a
// real virtualized list renders no rows — but have the stub render every row
// it is given through the real `useTurnCollapse`, the hook the prompts use.
// That keeps the part users actually trip over under test: whether the caret
// on a prompt agrees with the rows under it.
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
  /** Whether the viewport rests at the end of the list. */
  atBottom: { current: true },
  /** Distance from the top of the viewport for rows that are on screen. */
  offsets: { current: {} as Record<string, number> },
  /** Every distinct data payload handed to the list, in order. */
  dataLog: { current: [] as any[] },
  onEntriesUpdated: {
    current: null as
      | ((entries: any[], addType: string, loading: boolean) => void)
      | null,
  },
  setEntries: { current: [] as any[][] },
}));

vi.mock('@/lib/MessageList', async () => {
  const React = await import('react');
  const { useTurnCollapse } = await import('@/contexts/TurnCollapseContext');

  const Row = ({ item }: { item: any }) => {
    const isPrompt = item.content?.entry_type?.type === 'user_message';
    const turn = useTurnCollapse(isPrompt ? item.patchKey : undefined);
    return React.createElement(
      'div',
      { 'data-row': item.patchKey },
      turn.isCollapsible
        ? React.createElement(
            'button',
            {
              type: 'button',
              'aria-expanded': !turn.collapsed,
              'data-hidden': turn.hiddenCount,
              onClick: turn.toggle,
            },
            'toggle'
          )
        : null
    );
  };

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
        getOffsetFromTop: (matches: (item: any) => boolean) => {
          for (const [patchKey, top] of Object.entries(stub.offsets.current)) {
            if (matches({ patchKey })) return top;
          }
          return null;
        },
      },
      isAtBottom: () => stub.atBottom.current,
    }));

    return React.createElement(
      'div',
      { 'data-testid': 'message-list' },
      (props.data?.data ?? []).map((item: any) =>
        React.createElement(Row, { key: item.patchKey, item })
      )
    );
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
  const entries = {
    setEntries: (e: any[]) => {
      stub.setEntries.current.push(e);
    },
    reset: () => {},
  };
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
const otherAttempt = { id: 'attempt-2' } as WorkspaceWithSession;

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
const allKeys = conversation.map((e) => e.patchKey);
/** What a conversation opens as: only the latest turn expanded. */
const defaultKeys = ['setup', 'u1', 'u2', 'b1', 'b2', 'b3', 'b4'];

const listProps = () => {
  const props = stub.props.current;
  if (!props) throw new Error('message list was never rendered');
  return props;
};

const shownKeys = (): string[] =>
  (listProps().data?.data ?? []).map((d: PatchTypeWithKey) => d.patchKey);

const scrollModifier = () => listProps().data?.scrollModifier;

/** The row the scroll modifier pins, by key. */
const anchoredKey = () => shownKeys()[scrollModifier()?.location?.index];

const store = () => useTurnCollapseStore.getState();

/** The caret on a prompt's row, as the user would find it. */
const caret = (key: string) =>
  document.querySelector<HTMLButtonElement>(`[data-row="${key}"] button`);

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

/** Report the rows from `first` to `last` (by key) as on screen. */
const reportRows = (first: string, last: string = first) => {
  const keys = shownKeys();
  reportRange(keys.indexOf(first), keys.indexOf(last));
};

/**
 * The property that matters to someone looking at the screen: every prompt is
 * there, a prompt whose response is hidden says so and offers to expand it,
 * and a prompt whose response is showing offers to collapse it.
 */
const expectCaretsToMatchRows = (entries: PatchTypeWithKey[]) => {
  const shown = new Set(shownKeys());
  const turns = new Map<string, string[]>();
  for (const e of entries) {
    const type = (e.content as any).entry_type.type;
    if (type === 'user_message') {
      turns.set(e.patchKey, []);
      continue;
    }
    const owner = turnKeyOf(entries, e.patchKey);
    if (!owner || type === 'loading' || type === 'next_action') continue;
    if ((e.content as any).entry_type.status?.status === 'pending_approval') {
      continue;
    }
    turns.get(owner)!.push(e.patchKey);
  }

  for (const [key, response] of turns) {
    expect(shown.has(key), `prompt ${key} is on screen`).toBe(true);
    const button = caret(key);
    if (response.length === 0) {
      expect(button, `${key} has nothing to toggle`).toBeNull();
      continue;
    }
    const hidden = response.filter((k) => !shown.has(k));
    expect(button, `${key} has a caret`).not.toBeNull();
    if (hidden.length > 0) {
      // Collapsed means the whole response is gone, never part of it.
      expect(hidden, `${key} is hidden as a whole`).toEqual(response);
      expect(button!.getAttribute('aria-expanded')).toBe('false');
      expect(button!.dataset.hidden).toBe(String(response.length));
    } else {
      expect(button!.getAttribute('aria-expanded')).toBe('true');
    }
  }
};

beforeEach(() => {
  // Vitest runs without globals, so RTL never registers its automatic cleanup.
  // Without this, lists from earlier tests stay mounted, stay subscribed to the
  // collapse store, and overwrite `stub.props` when it changes.
  cleanup();
  stub.props.current = null;
  stub.rendered.current = null;
  stub.atBottom.current = true;
  stub.offsets.current = {};
  stub.dataLog.current = [];
  stub.onEntriesUpdated.current = null;
  stub.setEntries.current = [];
  act(() => store().reset());
});

/** A list showing the whole conversation, every turn expanded. */
const renderExpanded = () => {
  const result = render(<VirtualizedList attempt={attempt} />);
  stream(conversation);
  act(() => store().setAllCollapsed(false));
  return result;
};

describe('VirtualizedList entry plumbing', () => {
  it('hands over no data until entries arrive', () => {
    render(<VirtualizedList attempt={attempt} />);
    expect(listProps().data).toBeNull();
  });

  it('claims the collapse store for its attempt', () => {
    render(<VirtualizedList attempt={attempt} />);
    expect(store().ownerId).toBe('attempt-1');
  });

  it('tells the header whether there is anything to collapse', () => {
    render(<VirtualizedList attempt={attempt} />);
    expect(store().hasTurns).toBe(false);

    stream([prompt('u1')]);
    expect(store().hasTurns).toBe(false);

    stream(conversation);
    expect(store().hasTurns).toBe(true);
    expect(store().lastTurnKey).toBe('u2');
  });

  it('passes the unfiltered entries on to the entries context', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    expect(stub.setEntries.current.at(-1)).toEqual(conversation);
  });
});

describe('the view a conversation opens with', () => {
  it('expands only the latest turn', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    expect(shownKeys()).toEqual(defaultKeys);
    expectCaretsToMatchRows(conversation);
  });

  it('keeps a single turn open', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream([prompt('u1'), reply('a1')]);

    expect(shownKeys()).toEqual(['u1', 'a1']);
  });

  it('collapses history that loads in above afterwards', () => {
    // Long conversations load newest-first: the tail shows up, and seconds
    // later everything older is prepended above it.
    const tail = conversation.slice(6); // u2, b1..b4
    render(<VirtualizedList attempt={attempt} />);
    stream(tail);
    expect(shownKeys()).toEqual(['u2', 'b1', 'b2', 'b3', 'b4']);

    stream(conversation, 'historic');

    expect(shownKeys()).toEqual(defaultKeys);
    expectCaretsToMatchRows(conversation);
  });

  it('keeps the previous turn open when a new prompt is sent', () => {
    // Collapsing happens on opening only; while the task stays open, what
    // just happened stays there to scroll back through.
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    const next = [...conversation, prompt('u3'), reply('c1')];
    stream(next, 'running');

    expect(shownKeys()).toEqual([...defaultKeys, 'u3', 'c1']);
    expectCaretsToMatchRows(next);
  });

  it('collapses it on the next opening', () => {
    const next = [...conversation, prompt('u3'), reply('c1')];
    const first = render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    stream(next, 'running');
    first.unmount();

    render(<VirtualizedList attempt={attempt} />);
    stream(next);

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2', 'u3', 'c1']);
  });

  it('leaves a turn the user opened open when a new prompt is sent', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    act(() => caret('u1')!.click());

    stream([...conversation, prompt('u3'), reply('c1')], 'running');

    expect(shownKeys()).toEqual([
      'setup',
      'u1',
      'a1',
      'a2',
      'a3',
      'a4',
      'u2',
      'b1',
      'b2',
      'b3',
      'b4',
      'u3',
      'c1',
    ]);
  });

  it('holds for a long conversation', () => {
    // Forty turns of thirty entries: the shape where collapsing used to go
    // wrong. Opened, it is forty prompts and one response.
    const long: PatchTypeWithKey[] = [];
    for (let t = 1; t <= 40; t++) {
      long.push(prompt(`u${t}`));
      for (let r = 1; r <= 30; r++) long.push(reply(`r${t}.${r}`));
    }
    render(<VirtualizedList attempt={attempt} />);
    stream(long);

    expect(shownKeys()).toHaveLength(40 + 30);
    expect(shownKeys().slice(0, 40)).toEqual(
      Array.from({ length: 40 }, (_, i) => `u${i + 1}`)
    );
    expectCaretsToMatchRows(long);

    act(() => store().setAllCollapsed(true));
    expect(shownKeys()).toHaveLength(40);
    expectCaretsToMatchRows(long);

    act(() => store().setAllCollapsed(false));
    expect(shownKeys()).toHaveLength(long.length);
    expectCaretsToMatchRows(long);

    act(() => caret('u17')!.click());
    expect(shownKeys()).toHaveLength(long.length - 30);
    expectCaretsToMatchRows(long);
  });
});

describe('collapsing', () => {
  it('collapse all leaves the prompts and the pre-prompt entries', () => {
    renderExpanded();

    act(() => store().setAllCollapsed(true));

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2']);
    expectCaretsToMatchRows(conversation);
  });

  it('collapse all works from the opening view too', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    act(() => store().setAllCollapsed(true));

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2']);
  });

  it('expand all puts everything back', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    act(() => store().setAllCollapsed(true));
    act(() => store().setAllCollapsed(false));

    expect(shownKeys()).toEqual(allKeys);
    expectCaretsToMatchRows(conversation);
  });

  it('collapsing one turn leaves the others alone', () => {
    renderExpanded();

    act(() => caret('u1')!.click());

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2', 'b1', 'b2', 'b3', 'b4']);
    expectCaretsToMatchRows(conversation);
  });

  it('expanding one turn leaves the others alone', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    act(() => store().setAllCollapsed(true));

    act(() => caret('u1')!.click());

    expect(shownKeys()).toEqual(['setup', 'u1', 'a1', 'a2', 'a3', 'a4', 'u2']);
    expectCaretsToMatchRows(conversation);
  });

  it('round-trips a single turn back to the full list', () => {
    renderExpanded();

    act(() => caret('u2')!.click());
    act(() => caret('u2')!.click());

    expect(shownKeys()).toEqual(allKeys);
  });

  it('applies collapse-all to turns that backfill in above afterwards', () => {
    const tail = conversation.slice(6);
    render(<VirtualizedList attempt={attempt} />);
    stream(tail);
    act(() => store().setAllCollapsed(true));
    expect(shownKeys()).toEqual(['u2']);

    stream(conversation, 'historic');

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2']);
    expectCaretsToMatchRows(conversation);
  });

  it('applies expand-all to turns that backfill in above afterwards', () => {
    const tail = conversation.slice(6);
    render(<VirtualizedList attempt={attempt} />);
    stream(tail);
    act(() => store().setAllCollapsed(false));

    stream(conversation, 'historic');

    expect(shownKeys()).toEqual(allKeys);
  });

  it('shows a prompt sent after collapse all, along with its response', () => {
    renderExpanded();
    act(() => store().setAllCollapsed(true));

    stream([...conversation, prompt('u3'), reply('c1')], 'running');

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2', 'u3', 'c1']);
  });
});

describe('carets and rows across everything that can happen to a list', () => {
  // The report this guards against: a prompt whose response is hidden, with no
  // caret to bring it back. Rows and carets come out of the same snapshot, so
  // whatever sequence of emissions and clicks leads up to it, they agree.
  const next = [...conversation, prompt('u3'), reply('c1'), reply('c2')];
  const steps: [string, () => void][] = [
    ['opening', () => stream(conversation.slice(6))],
    ['backfill', () => stream(conversation, 'historic')],
    ['expand u1', () => act(() => caret('u1')!.click())],
    ['collapse all', () => act(() => store().setAllCollapsed(true))],
    ['expand u2', () => act(() => caret('u2')!.click())],
    ['streaming', () => stream([...conversation, reply('b5')], 'running')],
    ['follow-up', () => stream(next, 'running')],
    ['collapse u3', () => act(() => caret('u3')!.click())],
    ['expand all', () => act(() => store().setAllCollapsed(false))],
    ['collapse u1', () => act(() => caret('u1')!.click())],
    ['collapse all again', () => act(() => store().setAllCollapsed(true))],
    ['expand u3', () => act(() => caret('u3')!.click())],
  ];

  it('agree after every step', () => {
    render(<VirtualizedList attempt={attempt} />);
    let entries = conversation.slice(6);
    for (const [name, step] of steps) {
      step();
      if (name === 'backfill') entries = conversation;
      if (name === 'streaming') entries = [...conversation, reply('b5')];
      if (name === 'follow-up') entries = next;
      expectCaretsToMatchRows(entries);
    }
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

    act(() => caret('u3')!.click());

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

  it('stays visible in an older turn that is collapsed by default', () => {
    const older = [
      prompt('u1'),
      reply('a1'),
      pendingQuestion('q1'),
      prompt('u2'),
      reply('b1'),
    ];
    render(<VirtualizedList attempt={attempt} />);
    stream(older, 'running');

    expect(shownKeys()).toEqual(['u1', 'q1', 'u2', 'b1']);
  });

  it('promises a hidden count that matches what collapsing removes', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream(withQuestion, 'running');
    const before = shownKeys().length;

    act(() => caret('u3')!.click());

    // u3 owns c1 and q1, but only c1 can actually be hidden.
    expect(before - shownKeys().length).toBe(1);
    expect(caret('u3')!.dataset.hidden).toBe('1');
  });
});

describe('scrolling when the user collapses or expands', () => {
  const renderOnScreen = () => {
    renderExpanded();
    // The list has reported the whole conversation as on screen.
    reportRange(0, conversation.length - 1);
  };

  it('toggles a turn in place, without moving or rebuilding the list', () => {
    // The prompt being clicked is on screen, so nothing above the viewport
    // changes: the scroll offset still points at the same content. Rebuilding
    // the list here is what made a click blank the conversation for a moment.
    renderOnScreen();

    act(() => caret('u1')!.click());

    expect(shownKeys()).not.toContain('a1');
    expect(scrollModifier()).toBeUndefined();
  });

  it('has the list check that the clicked prompt stayed where it was', () => {
    // In place, but not on trust: replacing the last rows of a list can make
    // the browser clamp the scroll offset, which moves the prompt after all.
    renderOnScreen();
    stub.offsets.current = { u1: 64 };

    act(() => caret('u1')!.click());

    expect(scrollModifier()).toEqual({ type: 'hold-item', index: 1, top: 64 });
  });

  it('toggles in place however far down the prompt is', () => {
    renderOnScreen();
    reportRows('a3', 'b4'); // scrolled into u1's response; u2 is on screen

    act(() => caret('u2')!.click());

    expect(shownKeys()).toEqual([...allKeys.slice(0, 7)]);
    expect(scrollModifier()).toBeUndefined();
  });

  it('pins the owning prompt when the rows being read are collapsed away', () => {
    renderOnScreen();
    reportRows('b2', 'b3'); // inside u2's response

    act(() => store().setAllCollapsed(true));

    expect(scrollModifier()).toMatchObject({
      type: 'item-location',
      location: { align: 'start-no-overflow' },
      purgeItemSizes: true,
    });
    expect(anchoredKey()).toBe('u2');
  });

  it('keeps the top-most visible prompt in place on collapse all', () => {
    renderOnScreen();
    reportRows('a2', 'b1');

    act(() => store().setAllCollapsed(true));

    expect(anchoredKey()).toBe('u1');
  });

  it('puts the pinned row back at the height it was on screen', () => {
    renderOnScreen();
    act(() => store().setAllCollapsed(true)); // [setup, u1, u2]
    reportRows('u2');
    // u2 is the top row, starting 40px above the top of the viewport. Expanding
    // everything puts u1's response back above it.
    stub.offsets.current = { u2: -40 };

    act(() => store().setAllCollapsed(false));

    expect(anchoredKey()).toBe('u2');
    expect(scrollModifier().location.offset).toBe(40);
  });

  it('pins a row that is off screen to the top of the viewport', () => {
    renderOnScreen();
    reportRows('b2', 'b3');
    stub.offsets.current = { b2: 0, b3: 30 }; // u2 itself isn't mounted

    act(() => store().setAllCollapsed(true));

    expect(anchoredKey()).toBe('u2');
    expect(scrollModifier().location.offset).toBeUndefined();
  });

  it('re-anchors the rows you were on when expand-all follows collapse-all quickly', () => {
    // Between two quick clicks the list has not reported a fresh range: the
    // last report still describes the tall expanded list. Because the report
    // is pinned to those rows, the expand can put the exact same content back
    // under the viewport instead of jumping anywhere.
    renderOnScreen();
    reportRows('b1', 'b4');

    act(() => store().setAllCollapsed(true)); // items shrink, no new report
    act(() => store().setAllCollapsed(false));

    expect(anchoredKey()).toBe('b1');
  });

  it('leaves the position alone when it cannot tell what is on screen', () => {
    // Nothing ever reported on screen: the honest answer is to re-filter
    // without moving, not to guess.
    renderExpanded();
    stub.rendered.current = null;

    act(() => store().setAllCollapsed(true));

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2']);
    expect(scrollModifier()).toBeUndefined();
  });

  it('does nothing to a list that has no entries yet', () => {
    render(<VirtualizedList attempt={attempt} />);

    act(() => store().setAllCollapsed(true));

    expect(listProps().data).toBeNull();
  });
});

describe('scrolling when the stream updates', () => {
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
    reportRows('b1', 'b4');

    stream([...conversation, reply('b5')], 'running');

    expect(scrollModifier()).toEqual({
      type: 'auto-scroll-to-bottom',
      autoScroll: 'smooth',
    });
  });

  it('follows the spinner as output lands above it', () => {
    // The synthetic status row moves down with every entry, so this is not a
    // pure append — but nothing above the viewport changed.
    const running = (...replies: string[]) => [
      ...conversation,
      ...replies.map(reply),
      entry('spinner', 'loading'),
    ];
    render(<VirtualizedList attempt={attempt} />);
    stream(running('b5'), 'running');
    reportRows('b1', 'spinner');

    stream(running('b5', 'b6'), 'running');

    expect(scrollModifier()).toMatchObject({ type: 'auto-scroll-to-bottom' });
  });

  it('keeps up, without animation, while history is still arriving at the end', () => {
    // A slow connection delivers the newest process in pieces. Sitting still
    // would leave the user at the top of it instead of at the end.
    render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    reportRows('b1', 'b4');

    stream([...conversation, reply('b5')], 'initial');

    expect(scrollModifier()).toEqual({
      type: 'auto-scroll-to-bottom',
      autoScroll: 'auto',
    });
  });

  it('still follows output while a turn is collapsed', () => {
    renderExpanded();
    reportRange(0, conversation.length - 1);
    act(() => caret('u1')!.click());

    stream([...conversation, reply('b5')], 'running');

    expect(scrollModifier()).toMatchObject({ type: 'auto-scroll-to-bottom' });
    expect(shownKeys()).not.toContain('a1');
  });

  describe('when history is prepended above the viewport', () => {
    // How `useConversationHistory` loads a session: a reset emit, then the
    // tail of the conversation, then — once the remaining processes have been
    // streamed in batches — the whole history, which *prepends* everything
    // older above what is already on screen.
    const tail = conversation.slice(6); // u2, b1..b4

    const openWithTail = () => {
      render(<VirtualizedList attempt={attempt} />);
      stream([], 'initial', true);
      stream(tail, 'initial', false);
      // The list has settled at the end of the tail.
      reportRange(0, tail.length - 1);
    };

    it('stays at the end if that is where the user is', () => {
      openWithTail();

      stream(conversation, 'historic');

      expect(scrollModifier()).toMatchObject({
        type: 'item-location',
        location: { index: 'LAST', align: 'end' },
        purgeItemSizes: true,
      });
    });

    it('stays at the end while the agent is running, too', () => {
      openWithTail();

      stream(conversation, 'running');

      expect(scrollModifier()).toMatchObject({
        type: 'item-location',
        location: { index: 'LAST' },
      });
    });

    it('holds on to the rows being read if the user has scrolled up', () => {
      openWithTail();
      stub.atBottom.current = false;
      reportRows('b2', 'b3');
      stub.offsets.current = { b2: -12 };

      stream(conversation, 'historic');

      expect(anchoredKey()).toBe('b2');
      expect(scrollModifier()).toMatchObject({
        type: 'item-location',
        location: { offset: 12 },
        purgeItemSizes: true,
      });
    });

    it('still holds on when no fresh range arrived since a collapse', () => {
      // A collapse-all rebuilds the real list, which only reports its range a
      // frame later. If the backfill lands inside that window, the last
      // report — pinned to the rows it described — is still good enough.
      openWithTail();
      stub.atBottom.current = false;
      reportRows('b2', 'b3');
      act(() => store().setAllCollapsed(true)); // no new report after this

      stream(conversation, 'historic');

      expect(anchoredKey()).toBe('u2');
    });

    it('does not move when nothing was added above the viewport', () => {
      openWithTail();
      stub.atBottom.current = false;

      stream([...tail, reply('b5')], 'historic');

      expect(scrollModifier()).toMatchObject({ type: 'auto-scroll-to-bottom' });
    });
  });

  describe('when a new prompt is sent', () => {
    const next = [...conversation, prompt('u3'), entry('spinner', 'loading')];

    it('follows it, since nothing above the viewport changed', () => {
      render(<VirtualizedList attempt={attempt} />);
      stream(conversation);
      reportRows('b2', 'b4');

      stream(next, 'running');

      expect(shownKeys()).toEqual([...defaultKeys, 'u3', 'spinner']);
      expect(scrollModifier()).toMatchObject({ type: 'auto-scroll-to-bottom' });
    });

    it('leaves the view alone if the user is reading further up', () => {
      render(<VirtualizedList attempt={attempt} />);
      stream(conversation);
      stub.atBottom.current = false;
      reportRows('b1', 'b2');

      stream(next, 'running');

      // An append: no rebuild, and since the user isn't at the end,
      // following output is a no-op.
      expect(scrollModifier()).toMatchObject({ type: 'auto-scroll-to-bottom' });
    });
  });
});

describe('hidden count', () => {
  it('matches the number of entries the collapse actually removes', () => {
    renderExpanded();
    const before = shownKeys().length;

    act(() => caret('u1')!.click());

    expect(before - shownKeys().length).toBe(4);
    expect(caret('u1')!.dataset.hidden).toBe('4');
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

    act(() => caret('u1')!.click());

    expect(shownKeys()).toEqual(['u1']);
    expect(caret('u1')!.dataset.hidden).toBe('2');
  });

  it('grows while the agent works on a collapsed turn', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream([prompt('u1'), reply('a1')], 'running');
    act(() => caret('u1')!.click());

    stream([prompt('u1'), reply('a1'), reply('a2')], 'running');

    expect(shownKeys()).toEqual(['u1']);
    expect(caret('u1')!.dataset.hidden).toBe('2');
  });
});

describe('conversations with nothing to collapse', () => {
  it('shows entries that belong to no turn', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream([
      entry('s1', 'assistant_message'),
      entry('s2', 'assistant_message'),
    ]);

    expect(shownKeys()).toEqual(['s1', 's2']);
    expect(store().hasTurns).toBe(false);
  });

  it('keeps a lone prompt visible when collapsed', () => {
    render(<VirtualizedList attempt={attempt} />);
    stream([prompt('u1')]);

    act(() => store().setAllCollapsed(true));

    expect(shownKeys()).toEqual(['u1']);
    expect(caret('u1')).toBeNull();
  });

  it('offers a caret as soon as an empty turn gets its first entry', () => {
    // A follow-up starts as a prompt with nothing under it.
    render(<VirtualizedList attempt={attempt} />);
    stream([...conversation, prompt('u3')], 'running');
    expect(caret('u3')).toBeNull();
    // ...and the earlier turns keep theirs throughout.
    expect(caret('u1')).not.toBeNull();
    expect(caret('u2')).not.toBeNull();

    stream([...conversation, prompt('u3'), reply('c1')], 'running');

    expect(caret('u3')).not.toBeNull();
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

    act(() => caret('u3')!.click());

    expect(shownKeys()).toContain('spinner');
    expect(shownKeys()).not.toContain('c1');
  });

  it('keeps the next-action bar visible when the last turn is collapsed', () => {
    // Hiding it would leave no way to send a follow-up — the attempt looks
    // dead for no reason the user can see.
    render(<VirtualizedList attempt={attempt} />);
    stream(finished);

    act(() => caret('u2')!.click());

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

    expect(caret('u3')!.dataset.hidden).toBe('1');
  });
});

describe('toggles racing stream updates', () => {
  it('never commits a frame showing the collapsed entries after a toggle', () => {
    // A toggle updates the store synchronously; a stream emission can land
    // before React has re-rendered. However the two interleave, no list the
    // message list is actually handed may contain the entries the user just
    // collapsed — a frame of them re-expanded reads as the click not working.
    renderExpanded();
    const push = stub.onEntriesUpdated.current!;

    const before = stub.dataLog.current.length;
    act(() => {
      store().setTurnCollapsed('u1', true);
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

describe('other conversations', () => {
  // The collapse state lives in one global store, and the history hook's
  // loaders outlive the list that started them: the log stream of a running
  // agent stays open until the agent is done. Put together, a conversation the
  // user had left kept writing *its* turns into the store, and the one on
  // screen lost its carets and stopped responding to collapse-all.
  const other = [prompt('x1'), reply('y1'), prompt('x2'), reply('y2')];

  /** Open one conversation, leave it for another, and keep the first's callback. */
  const leaveForAnother = () => {
    const first = render(<VirtualizedList attempt={attempt} />);
    stream(other, 'running');
    const staleEmit = stub.onEntriesUpdated.current!;
    first.unmount();

    render(<VirtualizedList attempt={otherAttempt} />);
    stream(conversation);
    return (entries: PatchTypeWithKey[]) =>
      act(() => staleEmit(entries, 'running', false));
  };

  it('ignores an emission that arrives after the list has gone', () => {
    const { unmount } = render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    const staleEmit = stub.onEntriesUpdated.current!;
    const passedOn = stub.setEntries.current.length;
    unmount();

    act(() => staleEmit([...conversation, reply('b5')], 'running', false));

    expect(stub.setEntries.current).toHaveLength(passedOn);
    expect(store().ownerId).toBeNull();
    expect(store().hasTurns).toBe(false);
  });

  it('keeps the carets of the conversation on screen', () => {
    const lateEmission = leaveForAnother();

    lateEmission([...other, reply('y3')]);

    expect(store().ownerId).toBe('attempt-2');
    expect(store().lastTurnKey).toBe('u2');
    expectCaretsToMatchRows(conversation);
  });

  it('collapse-all still collapses the conversation on screen', () => {
    const lateEmission = leaveForAnother();
    lateEmission([...other, reply('y3')]);

    act(() => store().setAllCollapsed(true));

    expect(shownKeys()).toEqual(['setup', 'u1', 'u2']);
    expectCaretsToMatchRows(conversation);
  });

  it('keeps working however the two interleave', () => {
    const lateEmission = leaveForAnother();

    lateEmission([...other, reply('y3')]);
    act(() => store().setAllCollapsed(false));
    lateEmission([...other, reply('y3'), reply('y4')]);
    expect(shownKeys()).toEqual(allKeys);

    act(() => caret('u1')!.click());
    lateEmission([...other, prompt('x3')]);
    expect(shownKeys()).toEqual(defaultKeys);
    expectCaretsToMatchRows(conversation);

    act(() => store().setAllCollapsed(true));
    lateEmission(other);
    expect(shownKeys()).toEqual(['setup', 'u1', 'u2']);
    expectCaretsToMatchRows(conversation);
  });

  it('starts the next conversation from the defaults', () => {
    const { unmount } = render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    act(() => store().setAllCollapsed(false));
    unmount();

    render(<VirtualizedList attempt={otherAttempt} />);
    stream(conversation);

    expect(shownKeys()).toEqual(defaultKeys);
  });

  it('starts over when the attempt changes under a mounted list', () => {
    const { rerender } = render(<VirtualizedList attempt={attempt} />);
    stream(conversation);
    act(() => store().setAllCollapsed(false));

    rerender(<VirtualizedList attempt={otherAttempt} />);

    expect(store().ownerId).toBe('attempt-2');
    expect(store().collapseOlder).toBe(true);
    expect(store().overrides).toEqual({});
    expect(listProps().data).toBeNull();
  });

  it('gives the store up when it unmounts', () => {
    const { unmount } = render(<VirtualizedList attempt={attempt} />);
    stream(conversation);

    unmount();

    expect(store().ownerId).toBeNull();
    expect(store().hasTurns).toBe(false);
  });
});
