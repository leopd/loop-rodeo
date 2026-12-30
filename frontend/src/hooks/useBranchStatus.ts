import { useQuery } from '@tanstack/react-query';
import { attemptsApi } from '@/lib/api';

export function useBranchStatus(attemptId?: string) {
  return useQuery({
    queryKey: ['branchStatus', attemptId],
    queryFn: () => attemptsApi.getBranchStatus(attemptId!),
    enabled: !!attemptId,
    refetchInterval: 5000,
    // Branch status changes behind our back (an agent resolving a rebase
    // conflict, say), so cached data is never trusted on mount. Without this
    // the app-wide 5 minute staleTime shows the status from when the attempt
    // was last open (e.g. a conflict that's since been resolved) until the
    // first poll.
    staleTime: 0,
  });
}
