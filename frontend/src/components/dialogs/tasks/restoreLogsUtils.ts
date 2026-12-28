import {
  shouldShowInLogs,
  isCodingAgent,
  PROCESS_RUN_REASONS,
} from '@/constants/processes';
import type {
  RepoBranchStatus,
  ExecutionProcess,
  ExecutionProcessRepoState,
} from 'shared/types';

export type RestoreMode = 'retry' | 'reset';

export interface DeletedProcesses {
  deletedCount: number;
  deletedCoding: number;
  deletedSetup: number;
  deletedCleanup: number;
}

/**
 * Which processes a retry/reset drops from the history: for retry, those
 * after the target (the target itself is re-run); for reset, the target and
 * everything after it. Dropped and dev-server processes don't count.
 */
export function deletedProcesses(
  processes: ExecutionProcess[] | undefined,
  executionProcessId: string,
  mode: RestoreMode
): DeletedProcesses {
  const procs = (processes || []).filter(
    (p) => !p.dropped && shouldShowInLogs(p.run_reason)
  );
  const idx = procs.findIndex((p) => p.id === executionProcessId);
  const startIdx = mode === 'reset' ? idx : idx + 1;
  const toDelete = idx >= 0 ? procs.slice(startIdx) : [];
  return {
    deletedCount: toDelete.length,
    deletedCoding: toDelete.filter((p) => isCodingAgent(p.run_reason)).length,
    deletedSetup: toDelete.filter(
      (p) => p.run_reason === PROCESS_RUN_REASONS.SETUP_SCRIPT
    ).length,
    deletedCleanup: toDelete.filter(
      (p) => p.run_reason === PROCESS_RUN_REASONS.CLEANUP_SCRIPT
    ).length,
  };
}

export interface RepoResetInfo {
  repoId: string;
  repoName: string;
  targetSha: string | null;
  headOid: string | null;
  hasUncommitted: boolean;
  uncommittedCount: number;
  untrackedCount: number;
}

export interface RepoResetSummary {
  repoInfo: RepoResetInfo[];
  anyDirty: boolean;
  totalUncommitted: number;
  totalUntracked: number;
  /** Some repo isn't at the commit it had before the process ran. */
  needGitReset: boolean;
  /** A reset is needed and can run without discarding uncommitted work. */
  canGitReset: boolean;
}

/**
 * Joins each repo's pre-run commit with its current branch status, to tell
 * whether restoring the worktree needs a git reset and whether it would
 * discard uncommitted changes.
 */
export function summarizeRepoReset(
  repoStates: ExecutionProcessRepoState[],
  branchStatus: RepoBranchStatus[] | undefined
): RepoResetSummary {
  const repoInfo = repoStates.map((state) => {
    const bs = branchStatus?.find((b) => b.repo_id === state.repo_id);
    return {
      repoId: state.repo_id,
      repoName: bs?.repo_name ?? state.repo_id,
      targetSha: state.before_head_commit,
      headOid: bs?.head_oid ?? null,
      hasUncommitted: bs?.has_uncommitted_changes ?? false,
      uncommittedCount: bs?.uncommitted_count ?? 0,
      untrackedCount: bs?.untracked_count ?? 0,
    };
  });
  const anyDirty = repoInfo.some((r) => r.hasUncommitted);
  const needGitReset = repoInfo.some(
    (r) => !!r.targetSha && (r.targetSha !== r.headOid || r.hasUncommitted)
  );
  return {
    repoInfo,
    anyDirty,
    totalUncommitted: repoInfo.reduce((sum, r) => sum + r.uncommittedCount, 0),
    totalUntracked: repoInfo.reduce((sum, r) => sum + r.untrackedCount, 0),
    needGitReset,
    canGitReset: needGitReset && !anyDirty,
  };
}
