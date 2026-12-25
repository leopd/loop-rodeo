/** `/local-projects/<project>/tasks/<task>` and anything below it. */
const OPEN_TASK_PATH = /^\/local-projects\/[^/]+\/tasks\/[^/]+/;

export const isOpenTaskPath = (pathname: string) =>
  OPEN_TASK_PATH.test(pathname);

/**
 * Whether the global navbar gives up its row.
 *
 * Preview and diffs take the whole window on any screen. On a phone an open
 * task does too: its own header has a way back to the board, and the
 * conversation needs the height more than the navbar does.
 */
export function shouldHideNavbar({
  view,
  pathname,
  isPhone,
}: {
  view: string | null;
  pathname: string;
  isPhone: boolean;
}): boolean {
  if (view === 'preview' || view === 'diffs') return true;
  return isPhone && isOpenTaskPath(pathname);
}
