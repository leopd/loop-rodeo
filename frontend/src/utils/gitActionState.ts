import type { Merge, RepoBranchStatus } from 'shared/types';

/**
 * Why a merge or rebase button is disabled. Each maps to a tooltip under
 * `git.blocked.*`, so the user can see what would make the button work.
 * The order the checks run in is the order of precedence: the first reason
 * that applies is the one shown.
 */
export type GitActionBlocker =
  | 'agentRunning'
  | 'conflicts'
  | 'rebaseInProgress'
  | 'mergedPr'
  | 'openPr'
  | 'remoteTarget'
  | 'nothingToMerge'
  | 'behind'
  | 'uncommitted'
  | 'upToDate';

export interface GitActionState {
  enabled: boolean;
  /** Null when enabled. */
  blocker: GitActionBlocker | null;
  /** Commits the button would act on: ahead for merge, behind for rebase. */
  count: number;
}

export interface GitActionInputs {
  status: RepoBranchStatus;
  isAttemptRunning: boolean;
}

const hasPr = (merges: Merge[], status: 'open' | 'merged') =>
  merges.some((m) => m.type === 'pr' && m.pr_info.status === status);

/** Checks shared by merge and rebase, which both rewrite the branch. */
function commonBlocker({
  status,
  isAttemptRunning,
}: GitActionInputs): GitActionBlocker | null {
  if (isAttemptRunning) return 'agentRunning';
  if ((status.conflicted_files?.length ?? 0) > 0) return 'conflicts';
  if (status.is_rebase_in_progress) return 'rebaseInProgress';
  return null;
}

const state = (blocker: GitActionBlocker | null, count: number) => ({
  enabled: blocker === null,
  blocker,
  count,
});

/**
 * Whether a direct merge would succeed. Mirrors what the server refuses
 * (`merge_task_attempt` and `GitService::merge_changes`): an open PR, a
 * remote target, and a target that has moved on since the branch was made.
 * Uncommitted changes don't make the server fail, but the squash merge
 * only takes commits, so it would quietly leave them behind and archive
 * the workspace they are in.
 */
export function getMergeState(inputs: GitActionInputs): GitActionState {
  const { status } = inputs;
  const ahead = status.commits_ahead ?? 0;
  const behind = status.commits_behind ?? 0;
  const merges = status.merges ?? [];

  const blocker =
    commonBlocker(inputs) ??
    (hasPr(merges, 'merged') ? 'mergedPr' : null) ??
    (hasPr(merges, 'open') ? 'openPr' : null) ??
    (status.is_target_remote ? 'remoteTarget' : null) ??
    (ahead === 0 ? 'nothingToMerge' : null) ??
    (behind > 0 ? 'behind' : null) ??
    ((status.uncommitted_count ?? 0) > 0 ? 'uncommitted' : null);

  return state(blocker, ahead);
}

/**
 * Whether rebasing onto the current target would do anything. The server
 * refuses a worktree with uncommitted changes to tracked files
 * (`GitService::rebase_branch`); untracked files are fine.
 */
export function getRebaseState(inputs: GitActionInputs): GitActionState {
  const { status } = inputs;
  const behind = status.commits_behind ?? 0;

  const blocker =
    commonBlocker(inputs) ??
    (behind === 0 ? 'upToDate' : null) ??
    ((status.uncommitted_count ?? 0) > 0 ? 'uncommitted' : null);

  return state(blocker, behind);
}
