import { describe, expect, it } from 'vitest';

import type { PatchTypeWithKey } from '@/hooks/useConversationHistory';
import {
  computeTurns,
  filterEntries,
  isUserMessage,
  turnKeyOf,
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

describe('computeTurns', () => {
  it('opens a turn at each prompt and counts the entries it owns', () => {
    const turns = computeTurns([
      prompt('u1'),
      reply('a1'),
      reply('a2'),
      prompt('u2'),
      reply('a3'),
    ]);

    expect(turns).toEqual([
      { key: 'u1', hiddenCount: 2 },
      { key: 'u2', hiddenCount: 1 },
    ]);
  });

  it('ignores entries before the first prompt', () => {
    // Setup-script output arrives before anything the user typed. It belongs to
    // no turn, so no turn should claim it.
    const turns = computeTurns([
      stdout('s1'),
      stdout('s2'),
      prompt('u1'),
      reply('a1'),
    ]);

    expect(turns).toEqual([{ key: 'u1', hiddenCount: 1 }]);
  });

  it('gives a prompt with no response a zero count', () => {
    expect(computeTurns([prompt('u1')])).toEqual([
      { key: 'u1', hiddenCount: 0 },
    ]);
  });

  it('handles back-to-back prompts', () => {
    const turns = computeTurns([prompt('u1'), prompt('u2'), reply('a1')]);

    expect(turns).toEqual([
      { key: 'u1', hiddenCount: 0 },
      { key: 'u2', hiddenCount: 1 },
    ]);
  });

  it('counts stdout and every other visible entry type', () => {
    const turns = computeTurns([
      prompt('u1'),
      stdout('s1'),
      entry('t1', 'thinking'),
      entry('f1', 'user_feedback'),
    ]);

    expect(turns).toEqual([{ key: 'u1', hiddenCount: 3 }]);
  });

  it('excludes entries that render nothing from the count', () => {
    // token_usage_info returns null from the renderer, so counting it would
    // promise to hide more than the user can see.
    const turns = computeTurns([
      prompt('u1'),
      reply('a1'),
      entry('tok', 'token_usage_info'),
    ]);

    expect(turns).toEqual([{ key: 'u1', hiddenCount: 1 }]);
  });

  it('excludes the loading spinner and next-action bar from the count', () => {
    // They stay visible through a collapse, so counting them would promise to
    // hide more than actually disappears.
    const turns = computeTurns([
      prompt('u1'),
      reply('a1'),
      entry('spinner', 'loading'),
      entry('next', 'next_action'),
    ]);

    expect(turns).toEqual([{ key: 'u1', hiddenCount: 1 }]);
  });

  it('excludes a pending question from the count', () => {
    // It survives the collapse, so counting it would promise to hide something
    // that stays on screen.
    const turns = computeTurns([
      prompt('u1'),
      reply('a1'),
      question('q1', 'pending_approval'),
    ]);

    expect(turns).toEqual([{ key: 'u1', hiddenCount: 1 }]);
  });

  it('counts a question once it has been answered', () => {
    const turns = computeTurns([
      prompt('u1'),
      reply('a1'),
      question('q1', 'answered'),
    ]);

    expect(turns).toEqual([{ key: 'u1', hiddenCount: 2 }]);
  });

  it('gives a turn whose only entry is a pending question nothing to hide', () => {
    expect(
      computeTurns([prompt('u1'), question('q1', 'pending_approval')])
    ).toEqual([{ key: 'u1', hiddenCount: 0 }]);
  });

  it('returns no turns for a conversation with no prompts', () => {
    expect(computeTurns([stdout('s1'), reply('a1')])).toEqual([]);
    expect(computeTurns([])).toEqual([]);
  });

  it('builds fresh objects each call so results can be compared by value', () => {
    const entries = [prompt('u1'), reply('a1')];
    const first = computeTurns(entries);
    const second = computeTurns(entries);

    expect(first).toEqual(second);
    expect(first[0]).not.toBe(second[0]);
  });
});

describe('filterEntries', () => {
  const conversation = [
    stdout('s1'),
    prompt('u1'),
    reply('a1'),
    reply('a2'),
    prompt('u2'),
    reply('a3'),
  ];

  it('returns everything when nothing is collapsed', () => {
    expect(filterEntries(conversation, {})).toEqual(conversation);
  });

  it('drops a collapsed turn but keeps its prompt', () => {
    expect(keys(filterEntries(conversation, { u1: true }))).toEqual([
      's1',
      'u1',
      'u2',
      'a3',
    ]);
  });

  it('leaves pre-prompt entries visible even when every turn is collapsed', () => {
    expect(keys(filterEntries(conversation, { u1: true, u2: true }))).toEqual([
      's1',
      'u1',
      'u2',
    ]);
  });

  it('treats an explicit false the same as absent', () => {
    expect(filterEntries(conversation, { u1: false })).toEqual(conversation);
  });

  it('ignores collapse keys that belong to no entry', () => {
    // Stale keys from a previous attempt must not hide anything here.
    expect(filterEntries(conversation, { 'other:7': true })).toEqual(
      conversation
    );
  });

  it('does not mutate the input', () => {
    const input = [...conversation];
    filterEntries(input, { u1: true });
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

    expect(keys(filterEntries(blocked, { u1: true }))).toEqual(['u1', 'q1']);
  });

  it('hides a question that has already been answered', () => {
    const answered = [prompt('u1'), reply('a1'), question('q1', 'answered')];

    expect(keys(filterEntries(answered, { u1: true }))).toEqual(['u1']);
  });

  it('keeps the loading spinner of a collapsed turn', () => {
    // The spinner is what says "the agent is still working". Collapsing the
    // turn must not make a running attempt look idle.
    const running = [prompt('u1'), reply('a1'), entry('spinner', 'loading')];

    expect(keys(filterEntries(running, { u1: true }))).toEqual([
      'u1',
      'spinner',
    ]);
  });

  it('keeps the next-action bar when the last turn is collapsed', () => {
    // The bar holds the controls for sending a follow-up; hiding it leaves the
    // attempt with no visible way forward.
    const finished = [prompt('u1'), reply('a1'), entry('next', 'next_action')];

    expect(keys(filterEntries(finished, { u1: true }))).toEqual(['u1', 'next']);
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
