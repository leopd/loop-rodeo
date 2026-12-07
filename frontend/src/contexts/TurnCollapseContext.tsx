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

export const TurnCollapseProvider = ({
  turns,
  children,
}: {
  turns: ReadonlyMap<string, TurnView> | undefined;
  children: ReactNode;
}) => (
  <TurnCollapseContext.Provider value={turns ?? NO_TURNS}>
    {children}
  </TurnCollapseContext.Provider>
);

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
