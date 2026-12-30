import type { Diff } from 'shared/types';

/**
 * Move the item with `id` one place up (`offset` -1) or down (+1). Returns
 * `items` unchanged if `id` is missing or would move past either end.
 */
export function moveById<T extends { id: string }>(
  items: T[],
  id: string,
  offset: -1 | 1
): T[] {
  const from = items.findIndex((item) => item.id === id);
  const to = from + offset;
  if (from === -1 || to < 0 || to >= items.length) return items;

  const next = [...items];
  [next[from], next[to]] = [next[to], next[from]];
  return next;
}

/**
 * Group `diffs` by repo, in the order of `repoIds` (the project's repo
 * order). Files keep their order within a repo; diffs of repos not in
 * `repoIds` go last.
 */
export function sortDiffsByRepoOrder(diffs: Diff[], repoIds: string[]): Diff[] {
  const rank = new Map(repoIds.map((id, i) => [id, i]));
  const rankOf = (d: Diff) =>
    (d.repoId ? rank.get(d.repoId) : undefined) ?? repoIds.length;
  // Array.prototype.sort is stable, so ties keep their stream order.
  return [...diffs].sort((a, b) => rankOf(a) - rankOf(b));
}
