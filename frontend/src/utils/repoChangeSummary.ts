import type { Diff, RepoBranchStatus } from 'shared/types';

export interface RepoChangeSummary {
  fileCount: number;
  added: number;
  deleted: number;
  /** null when branch status hasn't loaded or git couldn't compute it */
  commitsAhead: number | null;
  commitsBehind: number | null;
}

export const EMPTY_REPO_CHANGE_SUMMARY: RepoChangeSummary = {
  fileCount: 0,
  added: 0,
  deleted: 0,
  commitsAhead: null,
  commitsBehind: null,
};

/**
 * Per-repo totals of the workspace diff (files / lines) plus commits
 * ahead/behind the target branch. Every repo in `repoIds` gets an entry, even
 * if it has no changes; diffs for unknown repos are ignored.
 */
export function summarizeRepoChanges(
  repoIds: string[],
  diffs: Diff[],
  branchStatus: RepoBranchStatus[] | null | undefined
): Record<string, RepoChangeSummary> {
  const summaries: Record<string, RepoChangeSummary> = {};
  for (const id of repoIds) {
    const status = branchStatus?.find((s) => s.repo_id === id);
    summaries[id] = {
      ...EMPTY_REPO_CHANGE_SUMMARY,
      commitsAhead: status?.commits_ahead ?? null,
      commitsBehind: status?.commits_behind ?? null,
    };
  }
  for (const diff of diffs) {
    const summary = diff.repoId ? summaries[diff.repoId] : undefined;
    if (!summary) continue;
    summary.fileCount += 1;
    summary.added += diff.additions ?? 0;
    summary.deleted += diff.deletions ?? 0;
  }
  return summaries;
}

export function hasEdits(summary: RepoChangeSummary | undefined): boolean {
  if (!summary) return false;
  return summary.fileCount > 0 || (summary.commitsAhead ?? 0) > 0;
}

/** Positive when `a` has more edits than `b`. */
function compareEdits(a: RepoChangeSummary, b: RepoChangeSummary): number {
  return (
    a.added + a.deleted - (b.added + b.deleted) ||
    a.fileCount - b.fileCount ||
    (a.commitsAhead ?? 0) - (b.commitsAhead ?? 0)
  );
}

/**
 * Splits repos into those with edits (most edits first) and those without
 * (original order preserved).
 */
export function groupReposByEdits<T extends { id: string }>(
  repos: T[],
  summaries: Record<string, RepoChangeSummary>
): { edited: T[]; unedited: T[] } {
  const edited = repos.filter((r) => hasEdits(summaries[r.id]));
  const unedited = repos.filter((r) => !hasEdits(summaries[r.id]));
  edited.sort((a, b) => compareEdits(summaries[b.id], summaries[a.id]));
  return { edited, unedited };
}

/**
 * The repo the diff panel should show by default: keep the current selection
 * while it has edits (so the selection doesn't hop between repos as an agent
 * works), otherwise move to the repo with the most edits. Returns `currentId`
 * (or the first repo) when no repo has edits.
 */
export function pickDefaultRepoId<T extends { id: string }>(
  repos: T[],
  summaries: Record<string, RepoChangeSummary>,
  currentId: string | null
): string | null {
  const current = repos.find((r) => r.id === currentId);
  if (current && hasEdits(summaries[current.id])) return current.id;
  const { edited } = groupReposByEdits(repos, summaries);
  return edited[0]?.id ?? current?.id ?? repos[0]?.id ?? null;
}
