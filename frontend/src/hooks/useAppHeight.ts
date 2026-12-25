import { useEffect, type RefObject } from 'react';
import {
  APP_HEIGHT_VAR,
  appHeightFor,
  shouldResetPageScroll,
} from '@/utils/appHeight';

/**
 * Keeps `--app-height` equal to the visible height of the page, so a shell
 * sized with it stays above the on-screen keyboard and inside the browser's
 * toolbars. Browsers without `visualViewport` keep the CSS fallback.
 *
 * `shellRef` is the element sized by the variable; see
 * `shouldResetPageScroll` for why it matters where focus is.
 */
export function useAppHeight(shellRef: RefObject<HTMLElement | null>) {
  useEffect(() => {
    const viewport = window.visualViewport;
    if (!viewport) return;
    const root = document.documentElement;

    const sync = () => {
      const height = appHeightFor(viewport);
      if (height !== null) root.style.setProperty(APP_HEIGHT_VAR, height);

      const shell = shellRef.current;
      const focusInShell =
        !!shell &&
        document.activeElement !== document.body &&
        shell.contains(document.activeElement);
      if (shouldResetPageScroll(viewport, window.scrollY, focusInShell)) {
        window.scrollTo(0, 0);
      }
    };

    sync();
    viewport.addEventListener('resize', sync);
    viewport.addEventListener('scroll', sync);
    return () => {
      viewport.removeEventListener('resize', sync);
      viewport.removeEventListener('scroll', sync);
      root.style.removeProperty(APP_HEIGHT_VAR);
    };
  }, [shellRef]);
}
