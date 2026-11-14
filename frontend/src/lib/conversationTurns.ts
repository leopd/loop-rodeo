/**
 * Turn segmentation for the attempt conversation.
 *
 * The conversation renders as one flat list of entries. A "turn" is a user
 * prompt plus everything the agent produced in response to it, up to the next
 * prompt — a grouping that only exists here, derived on the fly, so that the
 * UI can collapse a response without the backend knowing about it.
 */
import type { PatchTypeWithKey } from '@/hooks/useConversationHistory';
import type { ConversationTurn } from '@/stores/useTurnCollapseStore';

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

/**
 * Split the flat entry list into turns. Entries before the first user message
 * (setup script output and friends) belong to no turn and are never
 * collapsible.
 */
export const computeTurns = (
  entries: PatchTypeWithKey[]
): ConversationTurn[] => {
  const turns: ConversationTurn[] = [];
  for (const entry of entries) {
    if (isUserMessage(entry)) {
      turns.push({ key: entry.patchKey, hiddenCount: 0 });
    } else if (
      turns.length > 0 &&
      !isInvisible(entry) &&
      !isPinnedOpen(entry) &&
      !isTurnStatus(entry)
    ) {
      turns[turns.length - 1].hiddenCount++;
    }
  }
  return turns;
};

/** Drop the response entries of every collapsed turn, keeping the prompts. */
export const filterEntries = (
  entries: PatchTypeWithKey[],
  collapsed: Record<string, boolean>
): PatchTypeWithKey[] => {
  let turnKey: string | null = null;
  return entries.filter((entry) => {
    if (isUserMessage(entry)) {
      turnKey = entry.patchKey;
      return true;
    }
    if (isPinnedOpen(entry) || isTurnStatus(entry)) return true;
    return !(turnKey && collapsed[turnKey]);
  });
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
