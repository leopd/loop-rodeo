import { describe, expect, it } from 'vitest';

import {
  appHeightFor,
  shouldResetPageScroll,
  type ViewportMetrics,
} from './appHeight';

const viewport = (
  overrides: Partial<ViewportMetrics> = {}
): ViewportMetrics => ({
  height: 844,
  offsetTop: 0,
  scale: 1,
  ...overrides,
});

describe('appHeightFor', () => {
  it('is the visible height in pixels', () => {
    expect(appHeightFor(viewport())).toBe('844px');
  });

  it('shrinks with the viewport when the keyboard opens', () => {
    expect(appHeightFor(viewport({ height: 508 }))).toBe('508px');
  });

  it('rounds fractional heights, which high-density screens report', () => {
    expect(appHeightFor(viewport({ height: 663.67 }))).toBe('664px');
  });

  it('leaves the layout alone while the page is pinch-zoomed', () => {
    // Zoomed to 2x the viewport reports half the height; resizing the shell
    // to that would squash the page the user is trying to magnify.
    expect(appHeightFor(viewport({ height: 422, scale: 2 }))).toBeNull();
    expect(appHeightFor(viewport({ height: 1688, scale: 0.5 }))).toBeNull();
  });

  it('tolerates the scale not being exactly 1', () => {
    expect(appHeightFor(viewport({ scale: 1.004 }))).toBe('844px');
    expect(appHeightFor(viewport({ scale: 0.996 }))).toBe('844px');
  });

  it('ignores readings that are not a usable height', () => {
    expect(appHeightFor(viewport({ height: 0 }))).toBeNull();
    expect(appHeightFor(viewport({ height: -1 }))).toBeNull();
    expect(appHeightFor(viewport({ height: NaN }))).toBeNull();
    expect(appHeightFor(viewport({ height: Infinity }))).toBeNull();
  });
});

describe('shouldResetPageScroll', () => {
  it('does nothing while the page sits at the top', () => {
    expect(shouldResetPageScroll(viewport(), 0, true)).toBe(false);
  });

  it('undoes the scroll iOS makes to reveal a focused field in the shell', () => {
    expect(shouldResetPageScroll(viewport({ offsetTop: 120 }), 0, true)).toBe(
      true
    );
    expect(shouldResetPageScroll(viewport(), 120, true)).toBe(true);
  });

  it('leaves the scroll alone when focus is outside the shell', () => {
    // A dialog's field is positioned against the full-height page: the
    // browser's scroll is what keeps it above the keyboard.
    expect(
      shouldResetPageScroll(viewport({ offsetTop: 120 }), 120, false)
    ).toBe(false);
  });

  it('leaves the scroll alone while pinch-zoomed', () => {
    // Panning a zoomed page moves offsetTop constantly.
    expect(
      shouldResetPageScroll(viewport({ offsetTop: 300, scale: 2 }), 0, true)
    ).toBe(false);
  });
});
