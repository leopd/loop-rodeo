import type { Project } from 'shared/types';

const createdAt = (p: Project) =>
  new Date(p.created_at as unknown as string).getTime();

/**
 * The user's chosen order: ascending `sort_order`, newest first on ties. Ties
 * shouldn't happen once the server has numbered everything, but this keeps the
 * order stable if they do.
 */
export function sortProjects(projects: Project[]): Project[] {
  return [...projects].sort(
    (a, b) => a.sort_order - b.sort_order || createdAt(b) - createdAt(a)
  );
}

/**
 * Lay `projects` out in the order of `ids`, mirroring the server's reorder
 * rules: ids with no matching project are dropped, and projects missing from
 * `ids` (e.g. created since the order was taken) go first, in their given order.
 */
export function applyOrder(projects: Project[], ids: string[]): Project[] {
  const byId = new Map(projects.map((p) => [p.id, p]));
  const listed = new Set(ids);
  const unlisted = projects.filter((p) => !listed.has(p.id));
  const ordered = ids.flatMap((id) => byId.get(id) ?? []);
  return [...unlisted, ...ordered];
}

/**
 * Move `activeId` to where `overId` currently is, shifting the rest along —
 * what a sortable grid shows when one card is dropped onto another. Returns
 * `ids` unchanged if either id is missing or they're the same.
 */
export function moveId(
  ids: string[],
  activeId: string,
  overId: string
): string[] {
  const from = ids.indexOf(activeId);
  const to = ids.indexOf(overId);
  if (from === -1 || to === -1 || from === to) return ids;

  const next = [...ids];
  next.splice(from, 1);
  next.splice(to, 0, activeId);
  return next;
}

export function sameOrder(a: string[], b: string[]): boolean {
  return a.length === b.length && a.every((id, i) => id === b[i]);
}
