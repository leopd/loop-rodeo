import { act, renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';

import {
  useDiffViewMode,
  useDiffViewStore,
  useIgnoreWhitespaceDiff,
  useWrapTextDiff,
} from './useDiffViewStore';

const STORAGE_KEY = 'diff-view-preferences';
const initialState = useDiffViewStore.getState();

function saved() {
  const raw = localStorage.getItem(STORAGE_KEY);
  return raw ? JSON.parse(raw) : null;
}

beforeEach(() => {
  localStorage.clear();
  useDiffViewStore.setState(initialState, true);
});

describe('useDiffViewStore', () => {
  it('defaults to unified, ignoring whitespace, no wrapping', () => {
    const { result: mode } = renderHook(() => useDiffViewMode());
    const { result: ws } = renderHook(() => useIgnoreWhitespaceDiff());
    const { result: wrap } = renderHook(() => useWrapTextDiff());
    expect(mode.current).toBe('unified');
    expect(ws.current).toBe(true);
    expect(wrap.current).toBe(false);
  });

  it('toggle flips between unified and split', () => {
    const { result } = renderHook(() => useDiffViewMode());
    act(() => useDiffViewStore.getState().toggle());
    expect(result.current).toBe('split');
    act(() => useDiffViewStore.getState().toggle());
    expect(result.current).toBe('unified');
  });

  it('persists the view preferences but not the transient diff paths', () => {
    const s = useDiffViewStore.getState();
    s.setMode('split');
    s.setIgnoreWhitespace(false);
    s.setWrapText(true);
    s.setDiffPaths(['a.ts', 'b.ts']);

    expect(useDiffViewStore.getState().diffPaths).toEqual(['a.ts', 'b.ts']);
    expect(saved().state).toEqual({
      mode: 'split',
      ignoreWhitespace: false,
      wrapText: true,
    });
  });

  it('rehydrates saved preferences and keeps defaults for the rest', async () => {
    localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({ state: { mode: 'split' }, version: 0 })
    );
    await useDiffViewStore.persist.rehydrate();

    const s = useDiffViewStore.getState();
    expect(s.mode).toBe('split');
    expect(s.ignoreWhitespace).toBe(true);
    expect(s.wrapText).toBe(false);
    expect(s.diffPaths).toEqual([]);
  });
});
