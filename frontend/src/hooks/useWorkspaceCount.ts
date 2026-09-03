import { useQuery } from '@tanstack/react-query';
import { attemptsApi } from '@/lib/api';

export const workspaceCountKeys = {
  count: ['workspaceCount'] as const,
};

type Options = {
  enabled?: boolean;
};

/**
 * Currently unused: this only ever gated the Workspaces beta invitation, which we
 * removed along with the rest of the DOA new-UI push. Kept as a thin wrapper over
 * the attempt-count endpoint in case something else needs it.
 */
export function useWorkspaceCount(opts?: Options) {
  const enabled = opts?.enabled ?? true;

  return useQuery<number>({
    queryKey: workspaceCountKeys.count,
    queryFn: () => attemptsApi.getCount(),
    enabled,
    staleTime: 5 * 60 * 1000, // Cache for 5 minutes
  });
}
