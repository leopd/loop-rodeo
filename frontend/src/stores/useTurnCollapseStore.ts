import { create } from 'zustand';

/**
 * Collapse state for conversation "turns" — a user prompt plus every entry the
 * agent produced in response to it, up to the next user prompt.
 *
 * The conversation renders as a flat virtualized list, so collapsing a turn
 * means filtering its non-user entries out of the list data. This store holds
 * which turns are collapsed; VirtualizedList does the filtering.
 */

export type ConversationTurn = {
  /** patchKey of the user message that opens the turn */
  key: string;
  /** how many entries would be hidden if the turn is collapsed */
  hiddenCount: number;
};

type State = {
  turns: ConversationTurn[];
  collapsed: Record<string, boolean>;
  /** Bumped on every collapse-state change so the list can re-filter. */
  revision: number;
  /** Turn to keep anchored after a change (null = keep the top-most visible). */
  anchorKey: string | null;

  setTurns: (turns: ConversationTurn[]) => void;
  toggleTurn: (key: string) => void;
  setAllCollapsed: (collapsed: boolean) => void;
  reset: () => void;
};

const sameTurns = (a: ConversationTurn[], b: ConversationTurn[]) =>
  a.length === b.length &&
  a.every((t, i) => t.key === b[i].key && t.hiddenCount === b[i].hiddenCount);

/**
 * Fold a freshly computed turn list into what we already knew.
 *
 * Turns are recomputed from scratch on every stream update, and the history
 * hook legitimately emits a prompt before the entries behind it: a process that
 * has just been made visible starts with an empty entry list, and historic
 * entries arrive in batches afterwards. Taking those emissions at face value
 * makes a turn's hidden count drop to zero and its toggle vanish, only to come
 * back a moment later.
 *
 * So: a count that has been positive never falls back to zero, and a collapsed
 * turn is never forgotten — losing it would hide its entries with no way left
 * to bring them back. `reset()` is what clears this, when the attempt changes.
 */
const reconcileTurns = (
  previous: ConversationTurn[],
  next: ConversationTurn[],
  collapsed: Record<string, boolean>
): ConversationTurn[] => {
  if (previous.length === 0) return next;

  const knownCount = new Map(previous.map((t) => [t.key, t.hiddenCount]));
  const merged = next.map((turn) => {
    const known = knownCount.get(turn.key);
    return turn.hiddenCount === 0 && known
      ? { key: turn.key, hiddenCount: known }
      : turn;
  });

  const present = new Set(next.map((t) => t.key));
  for (const turn of previous) {
    if (!present.has(turn.key) && collapsed[turn.key]) merged.push(turn);
  }

  return merged;
};

export const useTurnCollapseStore = create<State>((set, get) => ({
  turns: [],
  collapsed: {},
  revision: 0,
  anchorKey: null,

  setTurns: (turns) => {
    const { turns: previous, collapsed } = get();
    const merged = reconcileTurns(previous, turns, collapsed);
    if (sameTurns(previous, merged)) return;
    set({ turns: merged });
  },

  toggleTurn: (key) =>
    set((s) => ({
      collapsed: { ...s.collapsed, [key]: !s.collapsed[key] },
      revision: s.revision + 1,
      anchorKey: key,
    })),

  setAllCollapsed: (collapsed) =>
    set((s) => ({
      collapsed: Object.fromEntries(s.turns.map((t) => [t.key, collapsed])),
      revision: s.revision + 1,
      anchorKey: null,
    })),

  reset: () => set({ turns: [], collapsed: {}, revision: 0, anchorKey: null }),
}));

/** Per-turn state for the toggle rendered on a user message. */
export function useTurnCollapse(key: string | undefined) {
  const collapsed = useTurnCollapseStore((s) =>
    key ? (s.collapsed[key] ?? false) : false
  );
  const turn = useTurnCollapseStore((s) =>
    key ? s.turns.find((t) => t.key === key) : undefined
  );
  const toggleTurn = useTurnCollapseStore((s) => s.toggleTurn);

  return {
    collapsed,
    hiddenCount: turn?.hiddenCount ?? 0,
    /**
     * False for a prompt with nothing after it. A collapsed turn always counts
     * as collapsible whatever the store currently says about it — otherwise the
     * control that reopens it could disappear while it is shut.
     */
    isCollapsible: collapsed || (turn?.hiddenCount ?? 0) > 0,
    toggle: () => {
      if (key) toggleTurn(key);
    },
  };
}

/** Expand-all / collapse-all controls for the attempt header. */
export function useTurnCollapseControls() {
  const hasTurns = useTurnCollapseStore((s) =>
    s.turns.some((t) => t.hiddenCount > 0)
  );
  const setAllCollapsed = useTurnCollapseStore((s) => s.setAllCollapsed);

  return { hasTurns, setAllCollapsed };
}
