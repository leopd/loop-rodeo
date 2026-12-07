import { create } from 'zustand';

import type { TurnCollapsePolicy } from '@/lib/conversationTurns';

/**
 * Which conversation "turns" are collapsed — a turn being a user prompt plus
 * every entry the agent produced in response to it, up to the next prompt.
 *
 * The store holds only what the user asked for (a `TurnCollapsePolicy`): the
 * turns themselves are derived from the entries by the conversation list, in
 * the same pass that filters the collapsed responses out of it. It lives in a
 * global store because the collapse-all buttons sit in the attempt header,
 * outside the list's part of the tree.
 *
 * Global means shared between conversations, so the state names its owner. A
 * list claims the store when it mounts, and reports from any other list are
 * dropped: without that, a conversation the user has navigated away from —
 * whose agent is still streaming — keeps describing *its* turns here, and the
 * collapse controls of the conversation on screen stop working.
 */

type State = TurnCollapsePolicy & {
  /** Attempt whose conversation this state belongs to. */
  ownerId: string | null;
  /** Bumped on every change the user makes, so the list can re-filter. */
  revision: number;
  /** Turn to keep anchored after a change (null = keep the top-most visible). */
  anchorKey: string | null;
  /** Whether the owner's conversation has anything to collapse. */
  hasTurns: boolean;
  /** The prompt of the owner's latest turn. */
  lastTurnKey: string | null;

  /** Start over with the defaults, on behalf of `ownerId`. */
  reset: (ownerId?: string | null) => void;
  /** Give the store up, if `ownerId` still holds it. */
  release: (ownerId: string) => void;
  /** The owner's list reporting what its conversation currently looks like. */
  describe: (
    ownerId: string,
    summary: { hasTurns: boolean; lastTurnKey: string | null }
  ) => void;
  setTurnCollapsed: (key: string, collapsed: boolean) => void;
  setAllCollapsed: (collapsed: boolean) => void;
};

/**
 * A conversation opens with only its latest turn expanded: the part being
 * worked on is in view, and the history above it is a list of prompts to
 * expand at will instead of thousands of rows to scroll through. That happens
 * once, on opening — see `openFrom`.
 */
const DEFAULTS = {
  collapseOlder: true,
  openFrom: null,
  overrides: {},
  revision: 0,
  anchorKey: null,
  hasTurns: false,
  lastTurnKey: null,
};

export const useTurnCollapseStore = create<State>((set, get) => ({
  ...DEFAULTS,
  ownerId: null,

  reset: (ownerId = null) => set({ ...DEFAULTS, ownerId }),

  release: (ownerId) => {
    if (get().ownerId === ownerId) set({ ...DEFAULTS, ownerId: null });
  },

  describe: (ownerId, { hasTurns, lastTurnKey }) => {
    const s = get();
    if (s.ownerId !== ownerId) return;
    // The first latest turn seen is where the opening view draws its line.
    const openFrom = s.openFrom ?? lastTurnKey;
    if (
      s.hasTurns === hasTurns &&
      s.lastTurnKey === lastTurnKey &&
      s.openFrom === openFrom
    ) {
      return;
    }
    set({ hasTurns, lastTurnKey, openFrom });
  },

  setTurnCollapsed: (key, collapsed) =>
    set((s) => ({
      overrides: { ...s.overrides, [key]: collapsed },
      revision: s.revision + 1,
      anchorKey: key,
    })),

  setAllCollapsed: (collapsed) =>
    set((s) => ({
      // Both directions are expressed through the default rather than by
      // listing turns, so they also cover history that hasn't loaded yet.
      // Collapsing draws the line at the latest turn and pins that one shut
      // too; a prompt sent afterwards falls after the line, and opens.
      collapseOlder: collapsed,
      openFrom: collapsed ? s.lastTurnKey : s.openFrom,
      overrides: collapsed && s.lastTurnKey ? { [s.lastTurnKey]: true } : {},
      revision: s.revision + 1,
      anchorKey: null,
    })),
}));

/** Expand-all / collapse-all controls for the attempt header. */
export function useTurnCollapseControls() {
  const hasTurns = useTurnCollapseStore((s) => s.hasTurns);
  const setAllCollapsed = useTurnCollapseStore((s) => s.setAllCollapsed);

  return { hasTurns, setAllCollapsed };
}
