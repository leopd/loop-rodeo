import {
  ArrowRight,
  GitBranch as GitBranchIcon,
  GitPullRequest,
  RefreshCw,
  Settings,
  AlertTriangle,
  CheckCircle,
  ExternalLink,
} from 'lucide-react';
import { Button } from '@/components/ui/button.tsx';
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from '@/components/ui/tooltip.tsx';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { Diff, RepoBranchStatus, Merge, Workspace } from 'shared/types';
import { ChangeTargetBranchDialog } from '@/components/dialogs/tasks/ChangeTargetBranchDialog';
import RepoSelector from '@/components/tasks/RepoSelector';
import { useTranslation } from 'react-i18next';
import { useAttemptRepo } from '@/hooks/useAttemptRepo';
import { useGitOperations } from '@/hooks/useGitOperations';
import { useRepoBranches } from '@/hooks';
import { useDiffStream } from '@/hooks/useDiffStream';
import {
  pickDefaultRepoId,
  summarizeRepoChanges,
} from '@/utils/repoChangeSummary';
import {
  getMergeState,
  getRebaseState,
  type GitActionState,
} from '@/utils/gitActionState';

/** How long the diff must sit still before branch status is re-read. */
const DIFF_SETTLE_MS = 500;

interface GitOperationsProps {
  selectedAttempt: Workspace;
  branchStatus: RepoBranchStatus[] | null;
  branchStatusError?: Error | null;
  isAttemptRunning: boolean;
  selectedBranch: string | null;
  layout?: 'horizontal' | 'vertical';
  /**
   * Stats-only diffs for the workspace, if the caller already streams them.
   * When omitted, GitOperations opens its own stats stream.
   */
  repoDiffStats?: Diff[];
}

export type GitOperationsInputs = Omit<
  GitOperationsProps,
  'selectedAttempt' | 'repoDiffStats'
>;

function GitOperations({
  selectedAttempt,
  branchStatus,
  branchStatusError,
  isAttemptRunning,
  selectedBranch,
  layout = 'horizontal',
  repoDiffStats,
}: GitOperationsProps) {
  const { t } = useTranslation('tasks');

  const { diffs: ownDiffStats } = useDiffStream(
    selectedAttempt.id,
    repoDiffStats === undefined,
    { statsOnly: true }
  );
  const diffStats = repoDiffStats ?? ownDiffStats;

  const repoSummaries = useMemo(() => {
    const repoIds = [
      ...new Set([
        ...diffStats.flatMap((d) => (d.repoId ? [d.repoId] : [])),
        ...(branchStatus ?? []).map((s) => s.repo_id),
      ]),
    ];
    return summarizeRepoChanges(repoIds, diffStats, branchStatus);
  }, [diffStats, branchStatus]);
  // Default to the repo with the most edits until the user picks one
  const pickDefault = useCallback(
    (repos: { id: string }[], currentId: string | null) =>
      pickDefaultRepoId(repos, repoSummaries, currentId),
    [repoSummaries]
  );

  const { repos, selectedRepoId, setSelectedRepoId } = useAttemptRepo(
    selectedAttempt.id,
    { pickDefaultRepoId: pickDefault }
  );
  const git = useGitOperations(selectedAttempt.id, selectedRepoId ?? undefined);
  const { data: branches = [] } = useRepoBranches(selectedRepoId);
  const isChangingTargetBranch = git.states.changeTargetBranchPending;

  // Branch status is polled, so after an action it can show the old counts
  // for a few seconds. Actions wait for a fresh read before saying they are
  // done, so the buttons never offer to repeat what just happened.
  const queryClient = useQueryClient();
  const refreshBranchStatus = useCallback(
    () =>
      queryClient.refetchQueries({
        queryKey: ['branchStatus', selectedAttempt.id],
      }),
    [queryClient, selectedAttempt.id]
  );

  // Edits in the worktree change what merge and rebase can do (uncommitted
  // changes block both), and the diff stream hears about them long before
  // the next poll would.
  const diffSignature = useMemo(
    () =>
      diffStats
        .map(
          (d) =>
            `${d.repoId}:${d.newPath ?? d.oldPath}:${d.additions}:${d.deletions}`
        )
        .join('|'),
    [diffStats]
  );
  const lastDiffSignature = useRef(diffSignature);
  useEffect(() => {
    if (diffSignature === lastDiffSignature.current) return;
    lastDiffSignature.current = diffSignature;
    // While the agent runs the buttons are locked anyway.
    if (isAttemptRunning) return;
    const timer = setTimeout(() => {
      void refreshBranchStatus();
    }, DIFF_SETTLE_MS);
    return () => clearTimeout(timer);
  }, [diffSignature, isAttemptRunning, refreshBranchStatus]);

  // The agent usually commits as it finishes, so re-read the counts then.
  const wasRunning = useRef(isAttemptRunning);
  useEffect(() => {
    if (wasRunning.current && !isAttemptRunning) void refreshBranchStatus();
    wasRunning.current = isAttemptRunning;
  }, [isAttemptRunning, refreshBranchStatus]);

  // Local state for git operations
  const [merging, setMerging] = useState(false);
  const [rebasing, setRebasing] = useState(false);
  const [mergeSuccess, setMergeSuccess] = useState(false);
  const [rebaseSuccess, setRebaseSuccess] = useState(false);

  // Target branch change handlers
  const handleChangeTargetBranchClick = async (newBranch: string) => {
    const repoId = getSelectedRepoId();
    if (!repoId) return;
    await git.actions.changeTargetBranch({
      newTargetBranch: newBranch,
      repoId,
    });
  };

  const handleChangeTargetBranchDialogOpen = async () => {
    try {
      const result = await ChangeTargetBranchDialog.show({
        branches,
        isChangingTargetBranch: isChangingTargetBranch,
        repoName: selectedRepoName,
        offerRebase: canRebaseOntoAnotherBranch,
      });

      if (result.action === 'confirmed' && result.branchName) {
        const currentTarget = getSelectedRepoStatus()?.target_branch_name;
        if (result.rebase && currentTarget) {
          // The rebase endpoint switches the target branch too.
          await performRebase(result.branchName, currentTarget);
        } else {
          await handleChangeTargetBranchClick(result.branchName);
        }
      }
    } catch (error) {
      // User cancelled - do nothing
    }
  };

  const getSelectedRepoId = useCallback(() => {
    return selectedRepoId ?? repos[0]?.id;
  }, [selectedRepoId, repos]);

  const selectedRepoName = useMemo(() => {
    const repoId = getSelectedRepoId();
    return repos.find((repo) => repo.id === repoId)?.display_name;
  }, [getSelectedRepoId, repos]);

  const getSelectedRepoStatus = useCallback(() => {
    const repoId = getSelectedRepoId();
    return branchStatus?.find((r) => r.repo_id === repoId);
  }, [branchStatus, getSelectedRepoId]);

  // Memoize the selected repo status for use in button disabled states
  const selectedRepoStatus = useMemo(
    () => getSelectedRepoStatus(),
    [getSelectedRepoStatus]
  );

  const hasConflictsCalculated =
    (selectedRepoStatus?.conflicted_files?.length ?? 0) > 0;

  // Memoize merge status information to avoid repeated calculations
  const mergeInfo = useMemo(() => {
    const selectedRepoStatus = getSelectedRepoStatus();
    if (!selectedRepoStatus?.merges)
      return {
        hasOpenPR: false,
        openPR: null,
        hasMergedPR: false,
        mergedPR: null,
        hasMerged: false,
        latestMerge: null,
      };

    const openPR = selectedRepoStatus.merges.find(
      (m: Merge) => m.type === 'pr' && m.pr_info.status === 'open'
    );

    const mergedPR = selectedRepoStatus.merges.find(
      (m: Merge) => m.type === 'pr' && m.pr_info.status === 'merged'
    );

    const merges = selectedRepoStatus.merges.filter(
      (m: Merge) =>
        m.type === 'direct' ||
        (m.type === 'pr' && m.pr_info.status === 'merged')
    );

    return {
      hasOpenPR: !!openPR,
      openPR,
      hasMergedPR: !!mergedPR,
      mergedPR,
      hasMerged: merges.length > 0,
      latestMerge: selectedRepoStatus.merges[0] || null, // Most recent merge
    };
  }, [getSelectedRepoStatus]);

  const mergeState = useMemo(
    () =>
      selectedRepoStatus
        ? getMergeState({ status: selectedRepoStatus, isAttemptRunning })
        : null,
    [selectedRepoStatus, isAttemptRunning]
  );
  const rebaseState = useMemo(
    () =>
      selectedRepoStatus
        ? getRebaseState({ status: selectedRepoStatus, isAttemptRunning })
        : null,
    [selectedRepoStatus, isAttemptRunning]
  );
  // Rebasing onto a different branch is offered from the target branch
  // dialog; being up to date with the current target doesn't rule it out.
  const canRebaseOntoAnotherBranch =
    !!rebaseState &&
    (rebaseState.enabled || rebaseState.blocker === 'upToDate');

  const targetBranchName =
    selectedRepoStatus?.target_branch_name ||
    selectedBranch ||
    t('git.branch.current');

  /** Tooltip saying what the button does, or why it can't. */
  const actionHint = (action: 'merge' | 'rebase', s: GitActionState) => {
    if (s.blocker === null) {
      return t(`git.hint.${action}`, {
        count: s.count,
        branch: targetBranchName,
      });
    }
    // Only the pluralised reasons take a count.
    const count =
      s.blocker === 'behind'
        ? (selectedRepoStatus?.commits_behind ?? 0)
        : s.blocker === 'uncommitted'
          ? (selectedRepoStatus?.uncommitted_count ?? 0)
          : undefined;
    return t(`git.blocked.${s.blocker}`, { count, branch: targetBranchName });
  };

  const mergeButtonLabel = useMemo(() => {
    if (mergeSuccess) return t('git.states.merged');
    if (merging) return t('git.states.merging');
    return t('git.states.merge');
  }, [mergeSuccess, merging, t]);

  const rebaseButtonLabel = useMemo(() => {
    if (rebaseSuccess) return t('git.states.rebased');
    if (rebasing) return t('git.states.rebasing');
    return t('git.states.rebase');
  }, [rebaseSuccess, rebasing, t]);

  const handleMergeClick = async () => {
    // Directly perform merge without checking branch status
    await performMerge();
  };

  const performMerge = async () => {
    try {
      setMerging(true);
      const repoId = getSelectedRepoId();
      if (!repoId) return;
      await git.actions.merge({
        repoId,
      });
      await refreshBranchStatus();
      setMergeSuccess(true);
      setTimeout(() => setMergeSuccess(false), 2000);
    } finally {
      setMerging(false);
    }
  };

  const performRebase = async (
    newBaseBranch: string,
    oldBaseBranch: string
  ) => {
    setRebasing(true);
    try {
      const repoId = getSelectedRepoId();
      if (!repoId) return;
      await git.actions.rebase({
        repoId,
        newBaseBranch,
        oldBaseBranch,
      });
      await refreshBranchStatus();
      // A clean rebase otherwise changes nothing on screen but a commit
      // count: say that it happened.
      setRebaseSuccess(true);
      setTimeout(() => setRebaseSuccess(false), 2000);
    } catch {
      // Conflicts show up in the branch status; other failures are reported
      // by useGitOperations.
    } finally {
      setRebasing(false);
    }
  };

  const handleRebaseClick = async () => {
    const target = getSelectedRepoStatus()?.target_branch_name;
    if (!target) return;
    await performRebase(target, target);
  };

  const isVertical = layout === 'vertical';

  const containerClasses = isVertical
    ? 'grid grid-cols-1 items-start gap-3 overflow-hidden'
    : 'flex items-center gap-2 overflow-hidden';

  const settingsBtnClasses = isVertical
    ? 'inline-flex h-5 w-5 p-0 hover:bg-muted'
    : 'hidden md:inline-flex h-5 w-5 p-0 hover:bg-muted';

  const actionsClasses = isVertical
    ? 'flex flex-wrap items-center gap-2'
    : 'shrink-0 flex items-center gap-2';

  const statusChips = (
    <div className="flex shrink-0 items-center gap-2 text-xs whitespace-nowrap">
      {(() => {
        if (hasConflictsCalculated) {
          return (
            <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-amber-100/60 dark:bg-amber-900/30 text-amber-700 dark:text-amber-300">
              <AlertTriangle className="h-3.5 w-3.5" />
              {t('git.status.conflicts')}
            </span>
          );
        }

        // `rebasing` covers the request itself, which can take a while on a
        // large worktree; the server-side flag covers a rebase stopped on
        // conflicts.
        if (rebasing || selectedRepoStatus?.is_rebase_in_progress) {
          return (
            <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-amber-100/60 dark:bg-amber-900/30 text-amber-700 dark:text-amber-300">
              <RefreshCw className="h-3.5 w-3.5 animate-spin" />
              {t('git.states.rebasing')}
            </span>
          );
        }

        if (mergeInfo.hasMergedPR) {
          return (
            <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-emerald-100/70 dark:bg-emerald-900/30 text-emerald-700 dark:text-emerald-300">
              <CheckCircle className="h-3.5 w-3.5" />
              {t('git.states.merged')}
            </span>
          );
        }

        if (mergeInfo.hasOpenPR && mergeInfo.openPR?.type === 'pr') {
          const prMerge = mergeInfo.openPR;
          return (
            <button
              onClick={() => window.open(prMerge.pr_info.url, '_blank')}
              className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-sky-100/60 dark:bg-sky-900/30 text-sky-700 dark:text-sky-300 hover:underline truncate max-w-[180px] sm:max-w-none"
              aria-label={t('git.pr.open', {
                number: Number(prMerge.pr_info.number),
              })}
            >
              <GitPullRequest className="h-3.5 w-3.5" />
              {t('git.pr.number', {
                number: Number(prMerge.pr_info.number),
              })}
              <ExternalLink className="h-3.5 w-3.5" />
            </button>
          );
        }

        // Ahead/behind counts live on the merge and rebase buttons.
        return null;
      })()}
    </div>
  );

  const branchChips = (
    <>
      {/* Task branch chip */}
      <TooltipProvider>
        <Tooltip>
          <TooltipTrigger asChild>
            <span className="hidden sm:inline-flex items-center gap-1.5 max-w-[280px] px-2 py-0.5 rounded-full bg-muted text-xs font-medium min-w-0">
              <GitBranchIcon className="h-3.5 w-3.5 text-muted-foreground shrink-0" />
              <span className="truncate">{selectedAttempt.branch}</span>
            </span>
          </TooltipTrigger>
          <TooltipContent side="bottom">
            {t('git.labels.taskBranch')}
          </TooltipContent>
        </Tooltip>
      </TooltipProvider>

      <ArrowRight className="hidden sm:inline h-4 w-4 text-muted-foreground" />

      {/* Target branch chip + change button */}
      <div className="flex items-center gap-1 min-w-0">
        <TooltipProvider>
          <Tooltip>
            <TooltipTrigger asChild>
              <span className="inline-flex items-center gap-1.5 max-w-[280px] px-2 py-0.5 rounded-full bg-muted text-xs font-medium min-w-0">
                <GitBranchIcon className="h-3.5 w-3.5 text-muted-foreground shrink-0" />
                <span className="truncate">{targetBranchName}</span>
              </span>
            </TooltipTrigger>
            <TooltipContent side="bottom">
              {t('rebase.dialog.targetLabel')}
            </TooltipContent>
          </Tooltip>
        </TooltipProvider>

        <TooltipProvider>
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                size="xs"
                onClick={handleChangeTargetBranchDialogOpen}
                disabled={isAttemptRunning || hasConflictsCalculated}
                className={settingsBtnClasses}
                aria-label={t('branches.changeTarget.dialog.title')}
              >
                <Settings className="h-3.5 w-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent side="bottom">
              {t('branches.changeTarget.dialog.title')}
            </TooltipContent>
          </Tooltip>
        </TooltipProvider>
      </div>
    </>
  );

  return (
    <div className="w-full border-b py-2">
      <div className={containerClasses}>
        {isVertical ? (
          <>
            {repos.length > 1 && (
              <RepoSelector
                repos={repos}
                selectedRepoId={getSelectedRepoId() ?? null}
                onRepoSelect={setSelectedRepoId}
                summaries={repoSummaries}
                disabled={isAttemptRunning}
                placeholder={t('repos.selector.placeholder', 'Select repo')}
              />
            )}
            <div className="flex flex-wrap items-center gap-2 min-w-0">
              {branchChips}
              {statusChips}
            </div>
          </>
        ) : (
          <>
            {repos.length > 0 && (
              <RepoSelector
                repos={repos}
                selectedRepoId={getSelectedRepoId() ?? null}
                onRepoSelect={setSelectedRepoId}
                summaries={repoSummaries}
                disabled={isAttemptRunning}
                placeholder={t('repos.selector.placeholder', 'Select repo')}
                className="w-auto max-w-[200px] rounded-full bg-muted border-0 h-6 px-2 py-0.5 text-xs font-medium"
              />
            )}
            <div className="flex flex-1 items-center justify-center gap-2 min-w-0 overflow-hidden">
              <div className="flex items-center gap-2 min-w-0 overflow-hidden">
                {branchChips}
              </div>
              {statusChips}
            </div>
          </>
        )}

        {/* Right: Actions */}
        {branchStatusError && !selectedRepoStatus ? (
          <div className="flex items-center gap-2 text-xs text-destructive">
            <AlertTriangle className="h-3.5 w-3.5" />
            <span>{t('git.errors.branchStatusUnavailable')}</span>
          </div>
        ) : selectedRepoStatus ? (
          <div className={actionsClasses}>
            {mergeState && (
              <ActionButton
                hint={actionHint('merge', mergeState)}
                onClick={handleMergeClick}
                disabled={!mergeState.enabled || merging || mergeSuccess}
                className="border-success text-success hover:bg-success"
                label={mergeButtonLabel}
                icon={<GitBranchIcon className="h-3.5 w-3.5" />}
                count={
                  merging || mergeSuccess || mergeState.count === 0
                    ? null
                    : t('git.count.ahead', { count: mergeState.count })
                }
              />
            )}
            {rebaseState && (
              <ActionButton
                hint={actionHint('rebase', rebaseState)}
                onClick={handleRebaseClick}
                disabled={!rebaseState.enabled || rebasing || rebaseSuccess}
                className="border-warning text-warning hover:bg-warning"
                label={rebaseButtonLabel}
                icon={
                  <RefreshCw
                    className={`h-3.5 w-3.5 ${rebasing ? 'animate-spin' : ''}`}
                  />
                }
                count={
                  rebasing || rebaseSuccess || rebaseState.count === 0
                    ? null
                    : t('git.count.behind', { count: rebaseState.count })
                }
              />
            )}
          </div>
        ) : null}
      </div>
    </div>
  );
}

interface ActionButtonProps {
  hint: string;
  onClick: () => void;
  disabled: boolean;
  className: string;
  label: string;
  icon: React.ReactNode;
  /** Commits the action would take in, shown on the button; null hides it. */
  count: string | null;
}

/**
 * A merge or rebase button with a tooltip saying what it would do, or why it
 * is disabled. A disabled button gets no pointer events, so the tooltip
 * hangs off a wrapper instead.
 */
function ActionButton({
  hint,
  onClick,
  disabled,
  className,
  label,
  icon,
  count,
}: ActionButtonProps) {
  return (
    <TooltipProvider>
      <Tooltip>
        <TooltipTrigger asChild>
          <span className="inline-flex shrink-0" tabIndex={disabled ? 0 : -1}>
            <Button
              onClick={onClick}
              disabled={disabled}
              variant="outline"
              size="xs"
              // Fading alone leaves the green/amber readable as "go"; drain
              // the colour too so an unavailable action looks it.
              className={`${className} gap-1 shrink-0 disabled:grayscale`}
              aria-label={label}
              aria-description={hint}
            >
              {icon}
              <span>{label}</span>
              {count && <span className="tabular-nums">{count}</span>}
            </Button>
          </span>
        </TooltipTrigger>
        <TooltipContent side="bottom">{hint}</TooltipContent>
      </Tooltip>
    </TooltipProvider>
  );
}

export default GitOperations;
