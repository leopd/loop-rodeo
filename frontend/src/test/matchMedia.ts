import { act } from '@testing-library/react';

// jsdom has no `matchMedia`. This stands in for it: queries match only if the
// test says so, and changing one notifies listeners the way a resize would.

type Listener = (e: MediaQueryListEvent) => void;

export type FakeMatchMedia = {
  /** Make `query` match or stop matching, notifying anything subscribed. */
  set: (query: string, matches: boolean) => void;
  /** How many listeners are currently subscribed to `query`. */
  listenerCount: (query: string) => number;
  restore: () => void;
};

export function installMatchMedia(
  initial: Record<string, boolean> = {}
): FakeMatchMedia {
  const original = window.matchMedia;
  const state = new Map<string, boolean>(Object.entries(initial));
  const listeners = new Map<string, Set<Listener>>();
  const listenersFor = (query: string) => {
    let set = listeners.get(query);
    if (!set) listeners.set(query, (set = new Set()));
    return set;
  };

  window.matchMedia = ((query: string) => ({
    media: query,
    get matches() {
      return state.get(query) ?? false;
    },
    onchange: null,
    addEventListener: (_: string, fn: Listener) => listenersFor(query).add(fn),
    removeEventListener: (_: string, fn: Listener) =>
      listenersFor(query).delete(fn),
    addListener: (fn: Listener) => listenersFor(query).add(fn),
    removeListener: (fn: Listener) => listenersFor(query).delete(fn),
    dispatchEvent: () => true,
  })) as unknown as typeof window.matchMedia;

  return {
    set(query, matches) {
      state.set(query, matches);
      act(() => {
        for (const fn of [...listenersFor(query)]) {
          fn({ matches, media: query } as MediaQueryListEvent);
        }
      });
    },
    listenerCount: (query) => listenersFor(query).size,
    restore() {
      window.matchMedia = original;
    },
  };
}
