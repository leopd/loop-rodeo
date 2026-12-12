/**
 * Turn segmentation for the attempt conversation.
 *
 * The conversation renders as one flat list of entries. A "turn" is a user
 * prompt plus everything the agent produced in response to it, up to the next
 * prompt — a grouping that only exists here, derived on the fly, so that the
 * UI can collapse a response without the backend knowing about it.
 *
 * Everything the UI shows about turns comes out of one call to
 * `buildConversationView`: the rows to render *and* what each prompt's toggle
 * says about them. Deriving both from the same entries in the same pass is what
 * keeps them from disagreeing — a response can't be hidden without its prompt
 * knowing, because there is no second copy of the turn list to fall out of
 * date.
 */
import type { PatchTypeWithKey } from '@/hooks/useConversationHistory';

export const isUserMessage = (entry: PatchTypeWithKey) =>
  entry.type === 'NORMALIZED_ENTRY' &&
  entry.content.entry_type.type === 'user_message';

/** Entries that render nothing, so they shouldn't inflate the hidden count. */
export const isInvisible = (entry: PatchTypeWithKey) =>
  entry.type === 'NORMALIZED_ENTRY' &&
  entry.content.entry_type.type === 'token_usage_info';

/**
 * Entries a collapse must never hide: the agent is blocked on them, and the
 * control that unblocks it is inside the entry. DisplayConversationEntry
 * already pins these open against the per-entry expansion store; filtering
 * them out of the list would defeat that from the outside, leaving a stalled
 * attempt and nothing on screen explaining why.
 */
export const isPinnedOpen = (entry: PatchTypeWithKey) =>
  entry.type === 'NORMALIZED_ENTRY' &&
  entry.content.entry_type.type === 'tool_use' &&
  entry.content.entry_type.status.status === 'pending_approval';

/**
 * Synthetic entries the history hook appends to the running or finished tail
 * of a conversation: the next-action bar (the controls for sending the next
 * follow-up) and the loading spinner for a process that is still producing
 * output. They narrate the attempt's *current* state rather than belonging to
 * the response, so a collapse keeps them visible and doesn't count them.
 */
export const isTurnStatus = (entry: PatchTypeWithKey) =>
  entry.type === 'NORMALIZED_ENTRY' &&
  (entry.content.entry_type.type === 'next_action' ||
    entry.content.entry_type.type === 'loading');

/** Which turns are collapsed. */
export interface TurnCollapsePolicy {
  /**
   * The default for a turn the user hasn't touched: when set, every turn
   * before `openFrom` is collapsed. It is a rule rather than a list of keys,
   * so history that backfills in above arrives collapsed without anyone
   * having to know it exists.
   */
  collapseOlder: boolean;
  /**
   * The first turn the default leaves open; it and everything after it stay
   * open. Pinned to the latest turn when the conversation is first opened, so
   * prompts sent while it stays open don't fold up the turns before them —
   * the user can scroll back through what just happened. Null (or a key no
   * longer in the conversation) means the latest turn.
   */
  openFrom: string | null;
  /** Turns the user set explicitly, keyed by the prompt's patchKey. */
  overrides: Record<string, boolean>;
}

/** A turn as it is currently rendered. */
export interface TurnView {
  /** patchKey of the user message that opens the turn */
  key: string;
  collapsed: boolean;
  /** How many entries collapsing the turn hides (whether or not it is). */
  hiddenCount: number;
}

export interface ConversationView {
  /** The rows to render: everything but the responses of collapsed turns. */
  data: PatchTypeWithKey[];
  /** Every turn, oldest first, keyed by its prompt. */
  turns: Map<string, TurnView>;
  /** The prompt of the latest turn, or null before the first prompt. */
  lastTurnKey: string | null;
  /**
   * Where each expanded turn ends on screen: the patchKey of the last row it
   * renders, mapped to the execution process that ran the prompt. The
   * turn-status rows that follow don't count; they belong to the attempt, not
   * the turn. Collapsed turns have no entry: their end is hidden along with
   * the response.
   */
  turnEnds: Map<string, string>;
}

export const isTurnCollapsed = (
  policy: TurnCollapsePolicy,
  key: string,
  openByDefault: boolean
): boolean => policy.overrides[key] ?? (policy.collapseOlder && !openByDefault);

/**
 * Split the flat entry list into turns and drop the response entries of the
 * collapsed ones, keeping every prompt. Entries before the first user message
 * (setup script output and friends) belong to no turn and are always shown.
 */
export const buildConversationView = (
  entries: PatchTypeWithKey[],
  policy: TurnCollapsePolicy
): ConversationView => {
  let lastTurnKey: string | null = null;
  let hasOpenFrom = false;
  for (const entry of entries) {
    if (!isUserMessage(entry)) continue;
    lastTurnKey = entry.patchKey;
    if (entry.patchKey === policy.openFrom) hasOpenFrom = true;
  }
  const openFrom = hasOpenFrom ? policy.openFrom : lastTurnKey;
  let reachedOpenFrom = false;

  const turns = new Map<string, TurnView>();
  const data: PatchTypeWithKey[] = [];
  let turn: TurnView | null = null;
  // The last row shown for the current turn, and the process its prompt ran.
  let turnEnd: { key: string; processId: string } | null = null;
  const turnEnds = new Map<string, string>();
  const endTurn = () => {
    if (turnEnd) turnEnds.set(turnEnd.key, turnEnd.processId);
  };

  for (const entry of entries) {
    if (isUserMessage(entry)) {
      const key = entry.patchKey;
      turn = {
        key,
        collapsed: isTurnCollapsed(
          policy,
          key,
          (reachedOpenFrom ||= key === openFrom)
        ),
        hiddenCount: 0,
      };
      turns.set(key, turn);
      data.push(entry);
      endTurn();
      turnEnd = turn.collapsed
        ? null
        : { key, processId: entry.executionProcessId };
      continue;
    }
    if (!turn || isTurnStatus(entry)) {
      data.push(entry);
      continue;
    }
    if (isPinnedOpen(entry)) {
      data.push(entry);
      if (turnEnd) turnEnd.key = entry.patchKey;
      continue;
    }
    if (!isInvisible(entry)) turn.hiddenCount++;
    if (!turn.collapsed) {
      data.push(entry);
      if (turnEnd && !isInvisible(entry)) turnEnd.key = entry.patchKey;
    }
  }
  endTurn();

  return { data, turns, lastTurnKey, turnEnds };
};

/** Whether the conversation has any response a collapse would hide. */
export const hasCollapsibleTurns = (view: ConversationView): boolean => {
  for (const turn of view.turns.values()) {
    if (turn.hiddenCount > 0) return true;
  }
  return false;
};

/** The user message whose turn owns `key`, or null if it precedes every turn. */
export const turnKeyOf = (
  entries: PatchTypeWithKey[],
  key: string
): string | null => {
  let turnKey: string | null = null;
  for (const entry of entries) {
    if (isUserMessage(entry)) turnKey = entry.patchKey;
    if (entry.patchKey === key) return turnKey;
  }
  return null;
};

/**
 * Index of the first row at which two lists stop showing the same entry, or
 * Infinity if they show the same rows throughout. Everything before it is
 * untouched, which is what tells the list whether a change reached the part
 * the user is looking at.
 */
export const firstChangedRow = (
  previous: PatchTypeWithKey[],
  next: PatchTypeWithKey[]
): number => {
  const shared = Math.min(previous.length, next.length);
  for (let i = 0; i < shared; i++) {
    if (previous[i].patchKey !== next[i].patchKey) return i;
  }
  return previous.length === next.length ? Infinity : shared;
};
