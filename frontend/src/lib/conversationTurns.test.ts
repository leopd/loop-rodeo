import { describe, expect, it } from 'vitest';

import type { PatchTypeWithKey } from '@/hooks/useConversationHistory';
import {
  buildConversationView,
  firstChangedRow,
  hasCollapsibleTurns,
  isTurnCollapsed,
  isUserMessage,
  turnKeyOf,
  type TurnCollapsePolicy,
} from './conversationTurns';

type EntryKind =
  | 'user_message'
  | 'assistant_message'
  | 'thinking'
  | 'token_usage_info'
  | 'user_feedback'
  | 'loading'
  | 'next_action';

/** A `user_question` tool call in the given state. */
const question = (key: string, status: string): PatchTypeWithKey =>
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
        status:
          status === 'pending_approval'
            ? {
                status: 'pending_approval',
                approval_id: `${key}-id`,
                requested_at: '',
                timeout_at: '',
              }
            : { status, answer: 'yes' },
      },
      content: key,
      timestamp: null,
    },
  }) as unknown as PatchTypeWithKey;

/** A NORMALIZED_ENTRY shaped just enough for the turn logic to read it. */
const entry = (key: string, type: EntryKind): PatchTypeWithKey =>
  ({
    type: 'NORMALIZED_ENTRY',
    patchKey: key,
    executionProcessId: 'p1',
    content: {
      entry_type: { type },
      content: key,
      timestamp: null,
    },
  }) as unknown as PatchTypeWithKey;

const stdout = (key: string): PatchTypeWithKey =>
  ({
    type: 'STDOUT',
    patchKey: key,
    executionProcessId: 'p1',
    content: key,
  }) as unknown as PatchTypeWithKey;

const prompt = (key: string) => entry(key, 'user_message');
const reply = (key: string) => entry(key, 'assistant_message');

const keys = (entries: PatchTypeWithKey[]) => entries.map((e) => e.patchKey);

/** Nothing collapsed unless a test says so. */
const expanded: TurnCollapsePolicy = {
  collapseOlder: false,
  openFrom: null,
  overrides: {},
};
/** The default the app opens with: everything but the latest turn collapsed. */
const latestOnly: TurnCollapsePolicy = {
  collapseOlder: true,
  openFrom: null,
  overrides: {},
};
const withOverrides = (
  overrides: Record<string, boolean>,
  collapseOlder = false,
  openFrom: string | null = null
): TurnCollapsePolicy => ({ collapseOlder, openFrom, overrides });

const turnsOf = (
  entries: PatchTypeWithKey[],
  policy: TurnCollapsePolicy = expanded
) => [...buildConversationView(entries, policy).turns.values()];

const shown = (entries: PatchTypeWithKey[], policy: TurnCollapsePolicy) =>
  keys(buildConversationView(entries, policy).data);

describe('isUserMessage', () => {
  it('is true only for normalized user messages', () => {
    expect(isUserMessage(prompt('u1'))).toBe(true);
    expect(isUserMessage(reply('a1'))).toBe(false);
    expect(isUserMessage(stdout('s1'))).toBe(false);
    // Denied-tool feedback is authored by the user but is part of the agent's
    // turn, not a new prompt — it must not open a turn of its own.
    expect(isUserMessage(entry('f1', 'user_feedback'))).toBe(false);
  });
});

describe('isTurnCollapsed', () => {
  it('leaves every turn open when nothing asks otherwise', () => {
    expect(isTurnCollapsed(expanded, 'u1', false)).toBe(false);
    expect(isTurnCollapsed(expanded, 'u1', true)).toBe(false);
  });

  it('collapses every turn but the latest under the default', () => {
    expect(isTurnCollapsed(latestOnly, 'u1', false)).toBe(true);
    expect(isTurnCollapsed(latestOnly, 'u2', true)).toBe(false);
  });

  it('lets an explicit choice win in both directions', () => {
    const policy = withOverrides({ u1: false, u2: true }, true);

    // An older turn the user opened stays open; the latest turn the user shut
    // stays shut.
    expect(isTurnCollapsed(policy, 'u1', false)).toBe(false);
    expect(isTurnCollapsed(policy, 'u2', true)).toBe(true);
  });
});

describe('buildConversationView turns', () => {
  it('opens a turn at each prompt and counts the entries it owns', () => {
    const turns = turnsOf([
      prompt('u1'),
      reply('a1'),
      reply('a2'),
      prompt('u2'),
      reply('a3'),
    ]);

    expect(turns).toEqual([
      { key: 'u1', collapsed: false, hiddenCount: 2 },
      { key: 'u2', collapsed: false, hiddenCount: 1 },
    ]);
  });

  it('ignores entries before the first prompt', () => {
    // Setup-script output arrives before anything the user typed. It belongs to
    // no turn, so no turn should claim it.
    const turns = turnsOf([
      stdout('s1'),
      stdout('s2'),
      prompt('u1'),
      reply('a1'),
    ]);

    expect(turns).toEqual([{ key: 'u1', collapsed: false, hiddenCount: 1 }]);
  });

  it('gives a prompt with no response a zero count', () => {
    expect(turnsOf([prompt('u1')])).toEqual([
      { key: 'u1', collapsed: false, hiddenCount: 0 },
    ]);
  });

  it('handles back-to-back prompts', () => {
    const turns = turnsOf([prompt('u1'), prompt('u2'), reply('a1')]);

    expect(turns.map((t) => t.hiddenCount)).toEqual([0, 1]);
  });

  it('counts stdout and every other visible entry type', () => {
    const turns = turnsOf([
      prompt('u1'),
      stdout('s1'),
      entry('t1', 'thinking'),
      entry('f1', 'user_feedback'),
    ]);

    expect(turns[0].hiddenCount).toBe(3);
  });

  it('excludes entries that render nothing from the count', () => {
    // token_usage_info returns null from the renderer, so counting it would
    // promise to hide more than the user can see.
    const turns = turnsOf([
      prompt('u1'),
      reply('a1'),
      entry('tok', 'token_usage_info'),
    ]);

    expect(turns[0].hiddenCount).toBe(1);
  });

  it('excludes the loading spinner and next-action bar from the count', () => {
    // They stay visible through a collapse, so counting them would promise to
    // hide more than actually disappears.
    const turns = turnsOf([
      prompt('u1'),
      reply('a1'),
      entry('spinner', 'loading'),
      entry('next', 'next_action'),
    ]);

    expect(turns[0].hiddenCount).toBe(1);
  });

  it('excludes a pending question from the count', () => {
    // It survives the collapse, so counting it would promise to hide something
    // that stays on screen.
    const turns = turnsOf([
      prompt('u1'),
      reply('a1'),
      question('q1', 'pending_approval'),
    ]);

    expect(turns[0].hiddenCount).toBe(1);
  });

  it('counts a question once it has been answered', () => {
    const turns = turnsOf([
      prompt('u1'),
      reply('a1'),
      question('q1', 'answered'),
    ]);

    expect(turns[0].hiddenCount).toBe(2);
  });

  it('gives a turn whose only entry is a pending question nothing to hide', () => {
    expect(
      turnsOf([prompt('u1'), question('q1', 'pending_approval')])[0].hiddenCount
    ).toBe(0);
  });

  it('counts the same whether or not the turn is collapsed', () => {
    // The count is what the toggle advertises ("4 entries hidden"), so it has
    // to describe the turn, not the filtered list.
    const entries = [prompt('u1'), reply('a1'), reply('a2'), prompt('u2')];

    expect(turnsOf(entries, expanded)[0].hiddenCount).toBe(2);
    expect(turnsOf(entries, latestOnly)[0].hiddenCount).toBe(2);
  });

  it('returns no turns for a conversation with no prompts', () => {
    expect(turnsOf([stdout('s1'), reply('a1')])).toEqual([]);
    expect(turnsOf([])).toEqual([]);
  });

  it('names the latest turn', () => {
    expect(buildConversationView([], expanded).lastTurnKey).toBeNull();
    expect(buildConversationView([stdout('s1')], expanded).lastTurnKey).toBe(
      null
    );
    expect(
      buildConversationView(
        [prompt('u1'), reply('a1'), prompt('u2'), reply('a2')],
        expanded
      ).lastTurnKey
    ).toBe('u2');
  });
});

describe('buildConversationView turnEnds', () => {
  /** A prompt run by its own execution process, as each follow-up is. */
  const promptIn = (key: string, processId: string): PatchTypeWithKey => ({
    ...prompt(key),
    executionProcessId: processId,
  });

  const endsOf = (entries: PatchTypeWithKey[], policy = expanded) =>
    Object.fromEntries(buildConversationView(entries, policy).turnEnds);

  const conversation = [
    stdout('s1'),
    promptIn('u1', 'p1'),
    reply('a1'),
    reply('a2'),
    promptIn('u2', 'p2'),
    reply('b1'),
    entry('next', 'next_action'),
  ];

  it("ends each turn at its last response, with the prompt's process", () => {
    expect(endsOf(conversation)).toEqual({ a2: 'p1', b1: 'p2' });
  });

  it('ends a collapsed turn at its prompt', () => {
    expect(endsOf(conversation, latestOnly)).toEqual({ u1: 'p1', b1: 'p2' });
  });

  it('ends a turn with no response yet at its prompt', () => {
    expect(endsOf([promptIn('u1', 'p1')])).toEqual({ u1: 'p1' });
  });

  it('ignores the turn-status rows after the last turn', () => {
    const running = [
      promptIn('u1', 'p1'),
      reply('a1'),
      entry('p1:loading', 'loading'),
    ];

    expect(endsOf(running)).toEqual({ a1: 'p1' });
  });

  it('does not end a turn on a row that renders nothing', () => {
    expect(
      endsOf([
        promptIn('u1', 'p1'),
        reply('a1'),
        entry('t1', 'token_usage_info'),
      ])
    ).toEqual({ a1: 'p1' });
  });

  it('ends a collapsed turn at a question still waiting on the user', () => {
    const blocked = [
      promptIn('u1', 'p1'),
      reply('a1'),
      question('q1', 'pending_approval'),
      promptIn('u2', 'p2'),
    ];

    expect(endsOf(blocked, withOverrides({ u1: true }))).toEqual({
      q1: 'p1',
      u2: 'p2',
    });
  });

  it('has no ends before the first prompt', () => {
    expect(endsOf([stdout('s1'), reply('a1')])).toEqual({});
  });
});

describe('buildConversationView rows', () => {
  const conversation = [
    stdout('s1'),
    prompt('u1'),
    reply('a1'),
    reply('a2'),
    prompt('u2'),
    reply('a3'),
  ];

  it('returns everything when nothing is collapsed', () => {
    expect(buildConversationView(conversation, expanded).data).toEqual(
      conversation
    );
  });

  it('drops a collapsed turn but keeps its prompt', () => {
    expect(shown(conversation, withOverrides({ u1: true }))).toEqual([
      's1',
      'u1',
      'u2',
      'a3',
    ]);
  });

  it('leaves pre-prompt entries visible even when every turn is collapsed', () => {
    expect(shown(conversation, withOverrides({ u1: true, u2: true }))).toEqual([
      's1',
      'u1',
      'u2',
    ]);
  });

  it('ignores collapse keys that belong to no entry', () => {
    // Stale keys from a previous attempt must not hide anything here.
    expect(shown(conversation, withOverrides({ 'other:7': true }))).toEqual(
      keys(conversation)
    );
  });

  it('does not mutate the input', () => {
    const input = [...conversation];
    buildConversationView(input, latestOnly);
    expect(input).toEqual(conversation);
  });

  it('keeps a question the agent is blocked on', () => {
    // The agent cannot make progress until this is answered, and the answer
    // form lives inside the card. Hiding it strands the attempt behind a
    // control the user has no reason to connect to the missing question.
    const blocked = [
      prompt('u1'),
      reply('a1'),
      question('q1', 'pending_approval'),
    ];

    expect(shown(blocked, withOverrides({ u1: true }))).toEqual(['u1', 'q1']);
  });

  it('hides a question that has already been answered', () => {
    const answered = [prompt('u1'), reply('a1'), question('q1', 'answered')];

    expect(shown(answered, withOverrides({ u1: true }))).toEqual(['u1']);
  });

  it('keeps the loading spinner of a collapsed turn', () => {
    // The spinner is what says "the agent is still working". Collapsing the
    // turn must not make a running attempt look idle.
    const running = [prompt('u1'), reply('a1'), entry('spinner', 'loading')];

    expect(shown(running, withOverrides({ u1: true }))).toEqual([
      'u1',
      'spinner',
    ]);
  });

  it('keeps the next-action bar when the last turn is collapsed', () => {
    // The bar holds the controls for sending a follow-up; hiding it leaves the
    // attempt with no visible way forward.
    const finished = [prompt('u1'), reply('a1'), entry('next', 'next_action')];

    expect(shown(finished, withOverrides({ u1: true }))).toEqual([
      'u1',
      'next',
    ]);
  });
});

describe('the default view: only the latest turn open', () => {
  const conversation = [
    stdout('s1'),
    prompt('u1'),
    reply('a1'),
    prompt('u2'),
    reply('b1'),
    reply('b2'),
    prompt('u3'),
    reply('c1'),
    entry('next', 'next_action'),
  ];

  it('shows every prompt, and the response of the last one only', () => {
    expect(shown(conversation, latestOnly)).toEqual([
      's1',
      'u1',
      'u2',
      'u3',
      'c1',
      'next',
    ]);
  });

  it('marks the turns the way they are rendered', () => {
    expect(turnsOf(conversation, latestOnly)).toEqual([
      { key: 'u1', collapsed: true, hiddenCount: 1 },
      { key: 'u2', collapsed: true, hiddenCount: 2 },
      { key: 'u3', collapsed: false, hiddenCount: 1 },
    ]);
  });

  it('keeps a lone turn open', () => {
    const single = [prompt('u1'), reply('a1')];

    expect(shown(single, latestOnly)).toEqual(['u1', 'a1']);
  });

  it('leaves the turn it opened with open as new prompts arrive', () => {
    // Collapsing happens once, on opening. A conversation that stays open
    // keeps what happened in it on screen to scroll back through.
    const openedAt = withOverrides({}, true, 'u3');
    const next = [
      ...conversation.slice(0, -1),
      prompt('u4'),
      reply('d1'),
      prompt('u5'),
      reply('e1'),
    ];

    expect(shown(next, openedAt)).toEqual([
      's1',
      'u1',
      'u2',
      'u3',
      'c1',
      'u4',
      'd1',
      'u5',
      'e1',
    ]);
  });

  it('collapses history that backfills in above the turn it opened with', () => {
    const openedAt = withOverrides({}, true, 'u3');
    const tail = conversation.slice(6); // u3, c1, next

    expect(shown(tail, openedAt)).toEqual(['u3', 'c1', 'next']);
    expect(shown(conversation, openedAt)).toEqual([
      's1',
      'u1',
      'u2',
      'u3',
      'c1',
      'next',
    ]);
  });

  it('falls back to the latest turn if the one it opened with is gone', () => {
    // A retry replaces the process, and with it the prompt's key.
    const openedAt = withOverrides({}, true, 'gone');

    expect(shown(conversation, openedAt)).toEqual(
      shown(conversation, latestOnly)
    );
  });

  it('keeps an older turn the user opened open as the conversation grows', () => {
    const policy = withOverrides({ u1: false }, true, 'u3');
    const next = [...conversation.slice(0, -1), prompt('u4'), reply('d1')];

    expect(shown(next, policy)).toEqual([
      's1',
      'u1',
      'a1',
      'u2',
      'u3',
      'c1',
      'u4',
      'd1',
    ]);
  });

  it('keeps a blocking question in an older turn on screen', () => {
    const blocked = [
      prompt('u1'),
      reply('a1'),
      question('q1', 'pending_approval'),
      prompt('u2'),
      reply('b1'),
    ];

    expect(shown(blocked, latestOnly)).toEqual(['u1', 'q1', 'u2', 'b1']);
  });
});

describe('rows and turns agree', () => {
  // The property the whole design rests on: whatever the policy, the rows left
  // out of `data` are exactly the ones the turns say are hidden. A prompt can
  // then never sit over a hidden response without a toggle that says so.
  const conversation = [
    stdout('s1'),
    prompt('u1'),
    reply('a1'),
    entry('tok', 'token_usage_info'),
    question('q0', 'answered'),
    prompt('u2'),
    prompt('u3'),
    reply('c1'),
    question('q1', 'pending_approval'),
    prompt('u4'),
    reply('d1'),
    reply('d2'),
    entry('spinner', 'loading'),
  ];

  const policies: [string, TurnCollapsePolicy][] = [
    ['everything open', expanded],
    ['latest only', latestOnly],
    ['one collapsed', withOverrides({ u1: true })],
    ['all collapsed', withOverrides({ u4: true }, true)],
    ['older opened by hand', withOverrides({ u1: false, u3: false }, true)],
  ];

  it.each(policies)('%s', (_name, policy) => {
    const view = buildConversationView(conversation, policy);
    const visible = new Set(keys(view.data));

    let hiddenRows = 0;
    for (const e of conversation) {
      // Entries that render nothing don't count either way.
      if (!visible.has(e.patchKey) && e.patchKey !== 'tok') hiddenRows++;
    }
    const promised = [...view.turns.values()]
      .filter((t) => t.collapsed)
      .reduce((sum, t) => sum + t.hiddenCount, 0);

    expect(hiddenRows).toBe(promised);
    // Every prompt is always on screen, and each has a turn describing it.
    for (const key of ['u1', 'u2', 'u3', 'u4']) {
      expect(visible.has(key)).toBe(true);
      expect(view.turns.has(key)).toBe(true);
    }
  });
});

describe('hasCollapsibleTurns', () => {
  it('is false with no prompts, or prompts with nothing after them', () => {
    expect(
      hasCollapsibleTurns(buildConversationView([stdout('s1')], latestOnly))
    ).toBe(false);
    expect(
      hasCollapsibleTurns(
        buildConversationView([prompt('u1'), prompt('u2')], latestOnly)
      )
    ).toBe(false);
  });

  it('is true once some turn has a response, collapsed or not', () => {
    const entries = [prompt('u1'), reply('a1'), prompt('u2')];

    expect(hasCollapsibleTurns(buildConversationView(entries, expanded))).toBe(
      true
    );
    // Otherwise collapse-all would be a one-way door: the buttons that undo
    // it have to survive its own effect.
    expect(
      hasCollapsibleTurns(buildConversationView(entries, latestOnly))
    ).toBe(true);
  });
});

describe('firstChangedRow', () => {
  const rows = (...ks: string[]) => ks.map(reply);

  it('is Infinity when the same rows are shown', () => {
    expect(firstChangedRow(rows('a', 'b'), rows('a', 'b'))).toBe(Infinity);
    expect(firstChangedRow([], [])).toBe(Infinity);
  });

  it('points past the old rows for a pure append', () => {
    expect(firstChangedRow(rows('a', 'b'), rows('a', 'b', 'c'))).toBe(2);
  });

  it('points at the tail when only the last row is displaced', () => {
    // What streaming does: the spinner moves down as output lands above it.
    expect(
      firstChangedRow(rows('a', 'b', 'spinner'), rows('a', 'b', 'c', 'spinner'))
    ).toBe(2);
  });

  it('is zero when rows are prepended', () => {
    expect(firstChangedRow(rows('c', 'd'), rows('a', 'b', 'c', 'd'))).toBe(0);
  });

  it('points at the first removed row', () => {
    expect(firstChangedRow(rows('a', 'b', 'c', 'd'), rows('a', 'd'))).toBe(1);
  });

  it('points at the cut when rows are dropped from the end', () => {
    expect(firstChangedRow(rows('a', 'b', 'c'), rows('a'))).toBe(1);
  });
});

describe('turnKeyOf', () => {
  const conversation = [
    stdout('s1'),
    prompt('u1'),
    reply('a1'),
    prompt('u2'),
    reply('a2'),
  ];

  it('finds the prompt that owns an entry', () => {
    expect(turnKeyOf(conversation, 'a1')).toBe('u1');
    expect(turnKeyOf(conversation, 'a2')).toBe('u2');
  });

  it('reports a prompt as owned by itself', () => {
    expect(turnKeyOf(conversation, 'u2')).toBe('u2');
  });

  it('returns null for entries ahead of the first prompt', () => {
    expect(turnKeyOf(conversation, 's1')).toBeNull();
  });

  it('returns null for an unknown key', () => {
    expect(turnKeyOf(conversation, 'nope')).toBeNull();
  });
});
