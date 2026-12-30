import { useMemo } from 'react';
import { useQuery } from '@tanstack/react-query';
import type { ProjectActiveCount } from 'shared/types';
import { projectsApi } from '@/lib/api';

/** How often the project list re-checks how many agents are busy. */
export const ACTIVE_COUNTS_REFETCH_MS = 5000;

/** Index counts by project id; projects that aren't listed have none. */
export function toActiveCountMap(
  counts: ProjectActiveCount[] | undefined
): Record<string, number> {
  const map: Record<string, number> = {};
  for (const { project_id, active_tasks } of counts ?? []) {
    map[project_id] = active_tasks;
  }
  return map;
}

/**
 * Busy-task counts for every project, keyed by project id, polled while the
 * project list is open. A project missing from the map has no busy tasks.
 */
export function useProjectActiveCounts(): Record<string, number> {
  const { data } = useQuery({
    queryKey: ['projectActiveCounts'],
    queryFn: projectsApi.activeCounts,
    refetchInterval: ACTIVE_COUNTS_REFETCH_MS,
  });
  return useMemo(() => toActiveCountMap(data), [data]);
}
