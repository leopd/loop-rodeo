import { act, renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';

import {
  useTurnCollapse,
  useTurnCollapseControls,
  useTurnCollapseStore,
} from './useTurnCollapseStore';

const store = () => useTurnCollapseStore.getState();

const turns = (...specs: [string, number][]) =>
  specs.map(([key, hiddenCount]) => ({ key, hiddenCount }));

beforeEach(() => {
  // The store is a module singleton shared by every attempt panel, so each test
  // has to start from a known state.
  act(() => store().reset());
});

describe('setTurns reconciliation', () => {
  // The history hook emits a prompt before the entries behind it: a process
  // that has just been made visible starts with an empty entry list, and
  // historic entries arrive in batches. Those emissions must not blank out a
  // count we already know.
  it('keeps a known count when an emission reports the turn as empty', () => {
    act(() => store().setTurns(turns(['u1', 6], ['u2', 2])));
    act(() => store().setTurns(turns(['u1', 0], ['u2', 2])));

    expect(store().turns).toEqual(turns(['u1', 6], ['u2', 2]));
  });

  it('accepts zero for a turn it has never seen with entries', () => {
    act(() => store().setTurns(turns(['u1', 6])));
    act(() => store().setTurns(turns(['u1', 6], ['u2', 0])));

    expect(store().turns).toEqual(turns(['u1', 6], ['u2', 0]));
  });

  it('takes the new count once entries actually arrive', () => {
    act(() => store().setTurns(turns(['u1', 6])));
    act(() => store().setTurns(turns(['u1', 0])));
    act(() => store().setTurns(turns(['u1', 7])));

    expect(store().turns).toEqual(turns(['u1', 7]));
  });

  it('holds a count steady across a burst of empty emissions', () => {
    act(() => store().setTurns(turns(['u1', 4])));
    const counts: number[] = [];
    for (const emission of [0, 0, 4, 0, 5]) {
      act(() => store().setTurns(turns(['u1', emission])));
      counts.push(store().turns[0].hiddenCount);
    }

    expect(counts).toEqual([4, 4, 4, 4, 5]);
  });

  it('keeps a collapsed turn that drops out of an emission entirely', () => {
    // Forgetting it would hide its entries with no control left to reopen them.
    act(() => store().setTurns(turns(['u1', 4], ['u2', 2])));
    act(() => store().toggleTurn('u1'));

    act(() => store().setTurns(turns(['u2', 2])));

    expect(store().turns).toEqual(turns(['u2', 2], ['u1', 4]));
  });

  it('lets an expanded turn drop out of an emission', () => {
    act(() => store().setTurns(turns(['u1', 4], ['u2', 2])));
    act(() => store().setTurns(turns(['u2', 2])));

    expect(store().turns).toEqual(turns(['u2', 2]));
  });

  it('still forgets everything on reset', () => {
    act(() => store().setTurns(turns(['u1', 4])));
    act(() => store().toggleTurn('u1'));
    act(() => store().reset());
    act(() => store().setTurns(turns(['u1', 0])));

    expect(store().turns).toEqual(turns(['u1', 0]));
  });

  it('keeps its array identity while emissions repeat an empty turn', () => {
    act(() => store().setTurns(turns(['u1', 4])));
    const first = store().turns;

    act(() => store().setTurns(turns(['u1', 0])));
    expect(store().turns).toBe(first);
  });
});

describe('setTurns', () => {
  it('records the turns of the current conversation', () => {
    act(() => store().setTurns(turns(['u1', 3], ['u2', 1])));
    expect(store().turns).toEqual(turns(['u1', 3], ['u2', 1]));
  });

  it('keeps the same array identity when nothing changed', () => {
    // Called on every stream update, so a no-op must not re-render subscribers.
    act(() => store().setTurns(turns(['u1', 3])));
    const first = store().turns;

    act(() => store().setTurns(turns(['u1', 3])));
    expect(store().turns).toBe(first);
  });

  it('updates when a count changes', () => {
    act(() => store().setTurns(turns(['u1', 3])));
    const first = store().turns;

    act(() => store().setTurns(turns(['u1', 4])));
    expect(store().turns).not.toBe(first);
    expect(store().turns).toEqual(turns(['u1', 4]));
  });

  it('updates when a turn is added', () => {
    act(() => store().setTurns(turns(['u1', 3])));
    act(() => store().setTurns(turns(['u1', 3], ['u2', 0])));
    expect(store().turns).toEqual(turns(['u1', 3], ['u2', 0]));
  });

  it('does not disturb collapse state', () => {
    act(() => store().setTurns(turns(['u1', 3])));
    act(() => store().toggleTurn('u1'));
    act(() => store().setTurns(turns(['u1', 5], ['u2', 2])));

    expect(store().collapsed.u1).toBe(true);
  });
});

describe('toggleTurn', () => {
  beforeEach(() => {
    act(() => store().setTurns(turns(['u1', 3], ['u2', 2])));
  });

  it('collapses then expands', () => {
    act(() => store().toggleTurn('u1'));
    expect(store().collapsed.u1).toBe(true);

    act(() => store().toggleTurn('u1'));
    expect(store().collapsed.u1).toBe(false);
  });

  it('leaves other turns alone', () => {
    act(() => store().toggleTurn('u1'));
    expect(store().collapsed.u2).toBeUndefined();
  });

  it('bumps the revision so the list re-filters', () => {
    const before = store().revision;
    act(() => store().toggleTurn('u1'));
    expect(store().revision).toBe(before + 1);
  });

  it('anchors on the toggled turn', () => {
    act(() => store().toggleTurn('u2'));
    expect(store().anchorKey).toBe('u2');
  });

  it('bumps the revision on every toggle, even repeats of the same turn', () => {
    // Two toggles of one turn land on the same collapsed value; if the revision
    // did not move, the second one would not re-filter the list.
    act(() => store().toggleTurn('u1'));
    act(() => store().toggleTurn('u1'));
    act(() => store().toggleTurn('u1'));
    expect(store().revision).toBe(3);
    expect(store().collapsed.u1).toBe(true);
  });
});

describe('setAllCollapsed', () => {
  beforeEach(() => {
    act(() => store().setTurns(turns(['u1', 3], ['u2', 2], ['u3', 0])));
  });

  it('collapses every known turn', () => {
    act(() => store().setAllCollapsed(true));
    expect(store().collapsed).toEqual({ u1: true, u2: true, u3: true });
  });

  it('expands every known turn', () => {
    act(() => store().setAllCollapsed(true));
    act(() => store().setAllCollapsed(false));
    expect(store().collapsed).toEqual({ u1: false, u2: false, u3: false });
  });

  it('overrides individual toggles in both directions', () => {
    act(() => store().toggleTurn('u2'));
    act(() => store().setAllCollapsed(true));
    expect(store().collapsed).toEqual({ u1: true, u2: true, u3: true });

    act(() => store().toggleTurn('u2'));
    act(() => store().setAllCollapsed(false));
    expect(store().collapsed).toEqual({ u1: false, u2: false, u3: false });
  });

  it('clears the anchor so the list keeps the top-most visible item', () => {
    act(() => store().toggleTurn('u1'));
    expect(store().anchorKey).toBe('u1');

    act(() => store().setAllCollapsed(true));
    expect(store().anchorKey).toBeNull();
  });

  it('bumps the revision', () => {
    const before = store().revision;
    act(() => store().setAllCollapsed(true));
    expect(store().revision).toBe(before + 1);
  });

  it('drops collapse state for expanded turns that are no longer present', () => {
    act(() => store().setTurns(turns(['u9', 1])));
    act(() => store().setAllCollapsed(true));

    expect(store().collapsed).toEqual({ u9: true });
  });

  it('still covers a collapsed turn that has dropped out of an emission', () => {
    // Collapsed turns are deliberately retained, so expand-all has to reach
    // them — otherwise their entries would stay hidden.
    act(() => store().toggleTurn('u1'));
    act(() => store().setTurns(turns(['u9', 1])));

    act(() => store().setAllCollapsed(false));

    expect(store().collapsed.u1).toBe(false);
  });

  it('leaves no stale keys behind once the attempt resets', () => {
    // reset() — not setAllCollapsed — is what stops one conversation's patch
    // keys leaking into the next.
    act(() => store().toggleTurn('u1'));
    act(() => store().reset());
    act(() => store().setTurns(turns(['u9', 1])));
    act(() => store().setAllCollapsed(true));

    expect(store().collapsed).toEqual({ u9: true });
  });

  it('is a no-op on collapse state when there are no turns', () => {
    act(() => store().reset());
    act(() => store().setAllCollapsed(true));
    expect(store().collapsed).toEqual({});
  });

  it('leaves a turn that arrives afterwards expanded', () => {
    // A prompt sent after collapse-all should show its response; the user is
    // watching that one work.
    act(() => store().setAllCollapsed(true));
    act(() =>
      store().setTurns(turns(['u1', 3], ['u2', 2], ['u3', 0], ['u4', 1]))
    );

    expect(store().collapsed.u4).toBeUndefined();
  });
});

describe('collapse-all and backfilled history', () => {
  // Long conversations load tail-first: collapse-all runs while most turns are
  // still unknown, and they later prepend in *above* the known ones.
  beforeEach(() => {
    act(() => store().setTurns(turns(['u5', 3], ['u6', 2])));
  });

  it('collapses turns that backfill in above the known ones', () => {
    act(() => store().setAllCollapsed(true));
    act(() =>
      store().setTurns(turns(['u1', 4], ['u2', 1], ['u5', 3], ['u6', 2]))
    );

    expect(store().collapsed).toEqual({
      u1: true,
      u2: true,
      u5: true,
      u6: true,
    });
  });

  it('keeps collapsing later backfills too', () => {
    act(() => store().setAllCollapsed(true));
    act(() => store().setTurns(turns(['u2', 1], ['u5', 3], ['u6', 2])));
    act(() =>
      store().setTurns(turns(['u1', 4], ['u2', 1], ['u5', 3], ['u6', 2]))
    );

    expect(store().collapsed.u1).toBe(true);
  });

  it('leaves backfilled turns expanded when nothing was collapsed', () => {
    act(() => store().setTurns(turns(['u1', 4], ['u5', 3], ['u6', 2])));

    expect(store().collapsed.u1).toBeUndefined();
  });

  it('stops once expand-all has been pressed', () => {
    act(() => store().setAllCollapsed(true));
    act(() => store().setAllCollapsed(false));
    act(() => store().setTurns(turns(['u1', 4], ['u5', 3], ['u6', 2])));

    expect(store().collapsed.u1).toBeUndefined();
  });

  it('still leaves a turn appended below expanded', () => {
    act(() => store().setAllCollapsed(true));
    act(() => store().setTurns(turns(['u5', 3], ['u6', 2], ['u7', 1])));

    expect(store().collapsed.u7).toBeUndefined();
  });

  it('collapses a prepend and spares an append in the same emission', () => {
    act(() => store().setAllCollapsed(true));
    act(() =>
      store().setTurns(turns(['u1', 4], ['u5', 3], ['u6', 2], ['u7', 1]))
    );

    expect(store().collapsed.u1).toBe(true);
    expect(store().collapsed.u7).toBeUndefined();
  });

  it('does not reach into a brand-new conversation after reset', () => {
    act(() => store().setAllCollapsed(true));
    act(() => store().reset());
    act(() => store().setTurns(turns(['v1', 2])));
    act(() => store().setTurns(turns(['v0', 2], ['v1', 2])));

    expect(store().collapsed).toEqual({});
  });
});

describe('reset', () => {
  it('clears everything', () => {
    act(() => store().setTurns(turns(['u1', 3])));
    act(() => store().toggleTurn('u1'));

    act(() => store().reset());

    expect(store().turns).toEqual([]);
    expect(store().collapsed).toEqual({});
    expect(store().revision).toBe(0);
    expect(store().anchorKey).toBeNull();
  });

  it('puts the revision back to the value the list treats as "no change"', () => {
    act(() => store().setTurns(turns(['u1', 3])));
    act(() => store().toggleTurn('u1'));
    act(() => store().reset());

    // VirtualizedList short-circuits on revision 0; if reset left it non-zero,
    // switching attempts would re-run the collapse effect against a stale list.
    expect(store().revision).toBe(0);
  });
});

describe('useTurnCollapse', () => {
  beforeEach(() => {
    act(() => store().setTurns(turns(['u1', 3], ['u2', 0])));
  });

  it('reports state for a turn and toggles it', () => {
    const { result } = renderHook(() => useTurnCollapse('u1'));

    expect(result.current.collapsed).toBe(false);
    expect(result.current.hiddenCount).toBe(3);
    expect(result.current.isCollapsible).toBe(true);

    act(() => result.current.toggle());
    expect(result.current.collapsed).toBe(true);
  });

  it('marks a turn with nothing to hide as not collapsible', () => {
    const { result } = renderHook(() => useTurnCollapse('u2'));

    expect(result.current.isCollapsible).toBe(false);
    expect(result.current.hiddenCount).toBe(0);
  });

  it('stays inert without a key', () => {
    const { result } = renderHook(() => useTurnCollapse(undefined));

    expect(result.current.collapsed).toBe(false);
    expect(result.current.isCollapsible).toBe(false);
    act(() => result.current.toggle());
    expect(store().revision).toBe(0);
  });

  it('reports an unknown key as expanded and not collapsible', () => {
    const { result } = renderHook(() => useTurnCollapse('nope'));

    expect(result.current.collapsed).toBe(false);
    expect(result.current.isCollapsible).toBe(false);
  });

  it('follows collapse-all', () => {
    const { result } = renderHook(() => useTurnCollapse('u1'));

    act(() => store().setAllCollapsed(true));
    expect(result.current.collapsed).toBe(true);

    act(() => store().setAllCollapsed(false));
    expect(result.current.collapsed).toBe(false);
  });

  it('picks up a changed hidden count as the response streams in', () => {
    const { result } = renderHook(() => useTurnCollapse('u1'));

    act(() => store().setTurns(turns(['u1', 7], ['u2', 0])));
    expect(result.current.hiddenCount).toBe(7);
  });
});

describe('useTurnCollapseControls', () => {
  it('hides the header buttons when there is nothing to collapse', () => {
    const { result } = renderHook(() => useTurnCollapseControls());
    expect(result.current.hasTurns).toBe(false);

    // A lone prompt with no response yet is not worth a collapse button.
    act(() => store().setTurns(turns(['u1', 0])));
    expect(result.current.hasTurns).toBe(false);
  });

  it('shows them once a turn has content', () => {
    const { result } = renderHook(() => useTurnCollapseControls());

    act(() => store().setTurns(turns(['u1', 0], ['u2', 1])));
    expect(result.current.hasTurns).toBe(true);
  });

  it('drives collapse-all and expand-all', () => {
    const { result } = renderHook(() => useTurnCollapseControls());
    act(() => store().setTurns(turns(['u1', 2], ['u2', 3])));

    act(() => result.current.setAllCollapsed(true));
    expect(store().collapsed).toEqual({ u1: true, u2: true });

    act(() => result.current.setAllCollapsed(false));
    expect(store().collapsed).toEqual({ u1: false, u2: false });
  });
});
