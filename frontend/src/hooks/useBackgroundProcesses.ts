import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { attemptsApi } from '@/lib/api';

/** The server re-reads the process table every 5s; no point asking faster. */
export const BACKGROUND_PROCESSES_POLL_MS = 5000;

const queryKey = (workspaceId?: string) => ['backgroundProcesses', workspaceId];

/** Processes the workspace's agents left running, and a way to stop them. */
export function useBackgroundProcesses(workspaceId?: string) {
  const queryClient = useQueryClient();

  const { data } = useQuery({
    queryKey: queryKey(workspaceId),
    queryFn: () => attemptsApi.getBackgroundProcesses(workspaceId!),
    enabled: !!workspaceId,
    refetchInterval: BACKGROUND_PROCESSES_POLL_MS,
  });

  const stop = useMutation({
    mutationFn: () => attemptsApi.stopBackgroundProcesses(workspaceId!),
    onSettled: () =>
      queryClient.invalidateQueries({ queryKey: queryKey(workspaceId) }),
  });

  return {
    processes: data?.processes ?? [],
    stopping: (data?.stopping ?? false) || stop.isPending,
    stop: () => stop.mutate(),
  };
}
