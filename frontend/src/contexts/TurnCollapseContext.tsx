import { createContext, useContext, type ReactNode } from 'react';

import type { TurnView } from '@/lib/conversationTurns';
import { useTurnCollapseStore } from '@/stores/useTurnCollapseStore';

/**
 * The conversation's turns as the list is rendering them right now.
 *
 * The list provides this from the same snapshot it takes its rows from, so a
 * prompt's toggle always describes the rows actually on screen: it is not
 * possible for a response to be filtered out while its prompt, reading some
 * other copy of the state, shows nothing to expand.
 */
const NO_TURNS: ReadonlyMap<string, TurnView> = new Map();

const TurnCollapseContext =
  createContext<ReadonlyMap<string, TurnView>>(NO_TURNS);

const NO_TURN_ENDS: ReadonlyMap<string, string> = new Map();

const TurnEndsContext =
  createContext<ReadonlyMap<string, string>>(NO_TURN_ENDS);

export const TurnCollapseProvider = ({
  turns,
  turnEnds,
  children,
}: {
  turns: ReadonlyMap<string, TurnView> | undefined;
  /** See `ConversationView.turnEnds`. */
  turnEnds?: ReadonlyMap<string, string>;
  children: ReactNode;
}) => (
  <TurnCollapseContext.Provider value={turns ?? NO_TURNS}>
    <TurnEndsContext.Provider value={turnEnds ?? NO_TURN_ENDS}>
      {children}
    </TurnEndsContext.Provider>
  </TurnCollapseContext.Provider>
);

/**
 * The execution process of the turn that ends at row `rowKey`, or undefined
 * if a turn doesn't end there.
 */
export function useTurnEndingAt(rowKey: string): string | undefined {
  return useContext(TurnEndsContext).get(rowKey);
}

/** Per-turn state for the toggle rendered on a user message. */
export function useTurnCollapse(key: string | undefined) {
  const turns = useContext(TurnCollapseContext);
  const setTurnCollapsed = useTurnCollapseStore((s) => s.setTurnCollapsed);

  const turn = key ? turns.get(key) : undefined;
  const collapsed = turn?.collapsed ?? false;
  const hiddenCount = turn?.hiddenCount ?? 0;

  return {
    collapsed,
    hiddenCount,
    /** False for a prompt with nothing after it: there is nothing to hide. */
    isCollapsible: hiddenCount > 0,
    toggle: () => {
      if (turn) setTurnCollapsed(turn.key, !collapsed);
    },
  };
}
