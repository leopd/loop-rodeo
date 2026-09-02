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

export const useTurnCollapseStore = create<State>((set, get) => ({
  turns: [],
  collapsed: {},
  revision: 0,
  anchorKey: null,

  setTurns: (turns) => {
    if (sameTurns(get().turns, turns)) return;
    set({ turns });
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
    /** False for a prompt with nothing after it — nothing to collapse. */
    isCollapsible: (turn?.hiddenCount ?? 0) > 0,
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
