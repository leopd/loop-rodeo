import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useCallback, useEffect, useMemo } from 'react';
import { attemptsApi } from '@/lib/api';
import type { RepoWithTargetBranch } from 'shared/types';

interface UseAttemptRepoOptions {
  enabled?: boolean;
  /**
   * Chooses the repo to select until the user picks one explicitly, given the
   * repos and the current selection. Consumers that don't pass this only fill
   * in an empty selection with the first repo. Should be memoized.
   */
  pickDefaultRepoId?: (
    repos: RepoWithTargetBranch[],
    currentId: string | null
  ) => string | null;
}

interface RepoSelection {
  id: string;
  /** True when the user picked this repo, false for automatic defaults */
  explicit: boolean;
}

export function useAttemptRepo(
  attemptId?: string,
  options: UseAttemptRepoOptions = {}
) {
  const { enabled = true, pickDefaultRepoId } = options;
  const queryClient = useQueryClient();

  const query = useQuery<RepoWithTargetBranch[]>({
    queryKey: ['attemptRepo', attemptId],
    queryFn: async () => {
      const repos = await attemptsApi.getRepos(attemptId!);
      return repos;
    },
    enabled: enabled && !!attemptId,
  });

  const repos = useMemo(() => query.data ?? [], [query.data]);

  // Use React Query cache for shared state across all hook consumers
  const { data: selection = null } = useQuery<RepoSelection | null>({
    queryKey: ['attemptRepoSelection', attemptId],
    queryFn: () => null,
    enabled: false,
    staleTime: Infinity,
  });
  const selectedRepoId = selection?.id ?? null;

  const setSelection = useCallback(
    (next: RepoSelection | null) => {
      queryClient.setQueryData(['attemptRepoSelection', attemptId], next);
    },
    [queryClient, attemptId]
  );

  const setSelectedRepoId = useCallback(
    (id: string | null) => {
      setSelection(id === null ? null : { id, explicit: true });
    },
    [setSelection]
  );

  // Fill an empty selection with the first repo, and follow the preferred
  // repo until the user makes an explicit choice
  useEffect(() => {
    if (repos.length === 0 || selection?.explicit) return;
    const preferredId = pickDefaultRepoId?.(repos, selection?.id ?? null);
    const preferred = repos.find((r) => r.id === preferredId)?.id;
    if (selection === null) {
      setSelection({ id: preferred ?? repos[0].id, explicit: false });
    } else if (preferred && preferred !== selection.id) {
      setSelection({ id: preferred, explicit: false });
    }
  }, [repos, selection, pickDefaultRepoId, setSelection]);

  return {
    repos,
    selectedRepoId,
    setSelectedRepoId,
    isLoading: query.isLoading,
    refetch: query.refetch,
  } as const;
}
