import { useMediaQuery } from '@/hooks/useMediaQuery';

/**
 * Phone-sized viewports: narrower than Tailwind's `sm` breakpoint, so the JS
 * layout switch lines up with `max-sm:` classes.
 *
 * This is narrower than the `isMobile` flag in `ProjectTasks`, which means
 * "no room for side-by-side panels" (below 1280px) and also covers tablets and
 * narrow desktop windows.
 */
export const PHONE_QUERY = '(max-width: 639px)';

export function useIsPhone(): boolean {
  return useMediaQuery(PHONE_QUERY);
}
