/** The parts of `window.visualViewport` the app shell cares about. */
export type ViewportMetrics = {
  height: number;
  offsetTop: number;
  scale: number;
};

/** CSS variable holding the height the app shell should fill. */
export const APP_HEIGHT_VAR = '--app-height';

/** A pinch-zoomed viewport reports its magnified size, which isn't a layout size. */
const isZoomed = (scale: number) => Math.abs(scale - 1) > 0.01;

/**
 * Height for the app shell, as a CSS length, or null to leave it unchanged.
 *
 * The visual viewport is the part of the page actually on screen: it shrinks
 * when the on-screen keyboard opens, which `100vh`/`100dvh` do not do on iOS.
 * It also shrinks when the user pinch-zooms, and that must not resize the
 * layout, so zoomed readings are ignored.
 */
export function appHeightFor(viewport: ViewportMetrics): string | null {
  if (isZoomed(viewport.scale)) return null;
  if (!Number.isFinite(viewport.height) || viewport.height <= 0) return null;
  return `${Math.round(viewport.height)}px`;
}

/**
 * Whether the page should be scrolled back to the top.
 *
 * iOS reveals a focused field by scrolling the whole page under the keyboard.
 * Once the shell has been resized to fit above the keyboard that scroll only
 * pushes the top of the shell off screen, so it is undone — but only while
 * focus is inside the shell. Dialogs are positioned against the full-height
 * page and still need the browser's scroll to keep their fields visible.
 */
export function shouldResetPageScroll(
  viewport: ViewportMetrics,
  pageScrollY: number,
  focusInShell: boolean
): boolean {
  if (isZoomed(viewport.scale)) return false;
  if (!focusInShell) return false;
  return viewport.offsetTop > 0 || pageScrollY > 0;
}
