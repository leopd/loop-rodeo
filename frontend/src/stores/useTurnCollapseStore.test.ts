import { beforeEach, describe, expect, it } from 'vitest';

import {
  buildConversationView,
  type TurnCollapsePolicy,
} from '@/lib/conversationTurns';
import type { PatchTypeWithKey } from '@/hooks/useConversationHistory';
import { useTurnCollapseStore } from './useTurnCollapseStore';

const store = () => useTurnCollapseStore.getState();

const entry = (key: string, type: string): PatchTypeWithKey =>
  ({
    type: 'NORMALIZED_ENTRY',
    patchKey: key,
    executionProcessId: 'p1',
    content: { entry_type: { type }, content: key, timestamp: null },
  }) as unknown as PatchTypeWithKey;

const prompt = (key: string) => entry(key, 'user_message');
const reply = (key: string) => entry(key, 'assistant_message');

const conversation = [
  prompt('u1'),
  reply('a1'),
  prompt('u2'),
  reply('b1'),
  prompt('u3'),
  reply('c1'),
];

/** What a list would render for these entries under the store's policy. */
const shown = (
  entries: PatchTypeWithKey[],
  policy: TurnCollapsePolicy = store()
) => buildConversationView(entries, policy).data.map((e) => e.patchKey);

/** Stand in for the list reporting its conversation, as it does on every emission. */
const describeAs = (owner: string, entries: PatchTypeWithKey[]) => {
  const view = buildConversationView(entries, store());
  store().describe(owner, {
    hasTurns: [...view.turns.values()].some((t) => t.hiddenCount > 0),
    lastTurnKey: view.lastTurnKey,
  });
};

beforeEach(() => {
  store().reset('attempt-1');
});

describe('defaults', () => {
  it('opens a conversation with only its latest turn expanded', () => {
    expect(shown(conversation)).toEqual(['u1', 'u2', 'u3', 'c1']);
  });

  it('starts with nothing to collapse until a list says otherwise', () => {
    expect(store().hasTurns).toBe(false);
    expect(store().lastTurnKey).toBeNull();
    expect(store().revision).toBe(0);
  });
});

describe('setTurnCollapsed', () => {
  it('expands an older turn and leaves the rest alone', () => {
    store().setTurnCollapsed('u1', false);

    expect(shown(conversation)).toEqual(['u1', 'a1', 'u2', 'u3', 'c1']);
  });

  it('collapses the latest turn', () => {
    store().setTurnCollapsed('u3', true);

    expect(shown(conversation)).toEqual(['u1', 'u2', 'u3']);
  });

  it('round-trips', () => {
    const before = shown(conversation);

    store().setTurnCollapsed('u2', false);
    store().setTurnCollapsed('u2', true);

    expect(shown(conversation)).toEqual(before);
  });

  it('signals the list and names the turn to keep in place', () => {
    store().setTurnCollapsed('u2', false);

    expect(store().revision).toBe(1);
    expect(store().anchorKey).toBe('u2');
  });

  it('survives the conversation growing', () => {
    // Nothing folds up as the conversation grows: the turn opened by hand,
    // the turn it opened with, and the new one are all still open.
    describeAs('attempt-1', conversation);
    store().setTurnCollapsed('u1', false);
    const grown = [...conversation, prompt('u4'), reply('d1')];
    describeAs('attempt-1', grown);

    expect(shown(grown)).toEqual(['u1', 'a1', 'u2', 'u3', 'c1', 'u4', 'd1']);
  });
});

describe('collapsing on open only', () => {
  it('draws the line at the latest turn it first hears about', () => {
    describeAs('attempt-1', conversation);

    expect(store().openFrom).toBe('u3');
  });

  it('does not move the line as new prompts arrive', () => {
    describeAs('attempt-1', conversation);
    const grown = [...conversation, prompt('u4'), reply('d1')];

    describeAs('attempt-1', grown);

    expect(store().openFrom).toBe('u3');
    expect(shown(grown)).toEqual(['u1', 'u2', 'u3', 'c1', 'u4', 'd1']);
  });

  it('waits for a prompt before drawing it', () => {
    // The reset emit, with nothing loaded yet.
    describeAs('attempt-1', []);

    expect(store().openFrom).toBeNull();
  });

  it('draws it afresh for the next conversation', () => {
    describeAs('attempt-1', conversation);

    store().reset('attempt-2');

    expect(store().openFrom).toBeNull();
  });
});

describe('setAllCollapsed', () => {
  beforeEach(() => describeAs('attempt-1', conversation));

  it('collapses every turn, the latest included', () => {
    store().setAllCollapsed(true);

    expect(shown(conversation)).toEqual(['u1', 'u2', 'u3']);
  });

  it('expands every turn', () => {
    store().setAllCollapsed(false);

    expect(shown(conversation)).toEqual(conversation.map((e) => e.patchKey));
  });

  it('overrides whatever was toggled by hand, in both directions', () => {
    store().setTurnCollapsed('u1', false);
    store().setAllCollapsed(true);
    expect(shown(conversation)).toEqual(['u1', 'u2', 'u3']);

    store().setTurnCollapsed('u2', true);
    store().setAllCollapsed(false);
    expect(shown(conversation)).toEqual(conversation.map((e) => e.patchKey));
  });

  it('clears the anchor so the top of the viewport is what stays put', () => {
    store().setTurnCollapsed('u1', false);

    store().setAllCollapsed(true);

    expect(store().anchorKey).toBeNull();
    expect(store().revision).toBe(2);
  });

  it('reaches history that has not loaded yet', () => {
    // Long conversations load newest-first. Whatever the user asked for has to
    // hold for the turns that backfill in above afterwards, or the button
    // visibly undoes itself as the history arrives.
    const tail = conversation.slice(4); // u3, c1
    store().reset('attempt-1');
    describeAs('attempt-1', tail);

    store().setAllCollapsed(true);
    expect(shown(conversation)).toEqual(['u1', 'u2', 'u3']);

    store().setAllCollapsed(false);
    expect(shown(conversation)).toEqual(conversation.map((e) => e.patchKey));
  });

  it('opens a prompt sent after collapse-all, along with its response', () => {
    store().setAllCollapsed(true);
    const grown = [...conversation, prompt('u4'), reply('d1')];

    // The turn that was latest when the button was pressed stays shut; the
    // new one is new activity and shows.
    expect(shown(grown)).toEqual(['u1', 'u2', 'u3', 'u4', 'd1']);
  });

  it('keeps later prompts open too after expand-all', () => {
    store().setAllCollapsed(false);
    const grown = [...conversation, prompt('u4'), reply('d1')];

    expect(shown(grown)).toEqual(grown.map((e) => e.patchKey));
  });

  it('still collapses everything when no latest turn has been reported', () => {
    store().reset('attempt-1');

    store().setAllCollapsed(true);

    // Nothing to pin shut, but the older turns follow the default.
    expect(store().overrides).toEqual({});
    expect(store().collapseOlder).toBe(true);
  });
});

describe('ownership', () => {
  it('takes reports from the list that owns the store', () => {
    describeAs('attempt-1', conversation);

    expect(store().hasTurns).toBe(true);
    expect(store().lastTurnKey).toBe('u3');
  });

  it('drops reports from any other conversation', () => {
    // The failure this guards against: a conversation the user has left, whose
    // agent is still streaming, keeps reporting. Taken at face value its turns
    // replace the ones on screen, and collapse-all then acts on prompts that
    // aren't there — i.e. does nothing.
    describeAs('attempt-1', conversation);

    store().describe('attempt-0', { hasTurns: false, lastTurnKey: 'x9' });

    expect(store().hasTurns).toBe(true);
    expect(store().lastTurnKey).toBe('u3');
  });

  it('collapse-all still pins the right turn after a stray report', () => {
    describeAs('attempt-1', conversation);
    store().describe('attempt-0', { hasTurns: true, lastTurnKey: 'x9' });

    store().setAllCollapsed(true);

    expect(shown(conversation)).toEqual(['u1', 'u2', 'u3']);
  });

  it('does not notify subscribers for a report that changes nothing', () => {
    describeAs('attempt-1', conversation);
    let notified = 0;
    const unsubscribe = useTurnCollapseStore.subscribe(() => notified++);

    describeAs('attempt-1', conversation);
    store().describe('attempt-0', { hasTurns: false, lastTurnKey: null });
    unsubscribe();

    expect(notified).toBe(0);
  });
});

describe('reset and release', () => {
  beforeEach(() => {
    describeAs('attempt-1', conversation);
    store().setTurnCollapsed('u1', false);
    store().setAllCollapsed(false);
  });

  it('reset hands the store to a new owner with the defaults', () => {
    store().reset('attempt-2');

    expect(store().ownerId).toBe('attempt-2');
    expect(store().collapseOlder).toBe(true);
    expect(store().overrides).toEqual({});
    expect(store().revision).toBe(0);
    expect(store().anchorKey).toBeNull();
    expect(store().hasTurns).toBe(false);
    expect(store().lastTurnKey).toBeNull();
  });

  it('reset without an owner leaves the store unclaimed', () => {
    store().reset();

    expect(store().ownerId).toBeNull();
    store().describe('attempt-1', { hasTurns: true, lastTurnKey: 'u3' });
    expect(store().hasTurns).toBe(false);
  });

  it('release clears the state when the owner lets go', () => {
    store().release('attempt-1');

    expect(store().ownerId).toBeNull();
    expect(store().hasTurns).toBe(false);
    expect(store().collapseOlder).toBe(true);
  });

  it('release from a previous owner does not disturb the current one', () => {
    // Unmount of the old list and mount of the new one are separate effects;
    // whichever runs second must not undo the first.
    store().reset('attempt-2');
    describeAs('attempt-2', conversation);

    store().release('attempt-1');

    expect(store().ownerId).toBe('attempt-2');
    expect(store().hasTurns).toBe(true);
  });
});
