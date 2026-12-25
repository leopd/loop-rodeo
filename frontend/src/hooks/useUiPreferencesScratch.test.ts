import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  useUiPreferencesStore,
  usePersistedCollapsedPaths,
} from '@/stores/useUiPreferencesStore';
import { useUiPreferencesScratch } from './useUiPreferencesScratch';

// The scratch stream is a websocket; stand in a loaded, empty record.
vi.mock('./useScratch', () => ({
  useScratch: () => ({
    scratch: null,
    isLoading: false,
    isConnected: true,
    error: null,
    updateScratch: vi.fn(async () => {}),
    deleteScratch: vi.fn(async () => {}),
  }),
}));

afterEach(cleanup);

// zustand 5 compares selector results by identity, so a selector that builds a
// new object or array each call makes React re-render until it gives up
// ("Maximum update depth exceeded"), which blanked every page via App.tsx.
describe('store selectors return stable values', () => {
  it('useUiPreferencesScratch renders and settles', () => {
    let renders = 0;
    const { result } = renderHook(() => {
      renders += 1;
      return useUiPreferencesScratch();
    });

    expect(result.current.storeState.contextBarPosition).toBe(
      useUiPreferencesStore.getState().contextBarPosition
    );
    expect(renders).toBeLessThan(5);
  });

  it('useUiPreferencesScratch still sees store changes', () => {
    const { result } = renderHook(() => useUiPreferencesScratch());
    const before = result.current.storeState.isTerminalVisible;

    act(() => useUiPreferencesStore.getState().toggleTerminal());

    expect(result.current.storeState.isTerminalVisible).toBe(!before);
  });

  it('usePersistedCollapsedPaths renders and settles with nothing saved', () => {
    let renders = 0;
    const { result } = renderHook(() => {
      renders += 1;
      return usePersistedCollapsedPaths('no-such-workspace');
    });

    expect(result.current[0].size).toBe(0);
    expect(renders).toBeLessThan(5);
  });
});
