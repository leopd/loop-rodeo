import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { looptagsApi } from '@/lib/api';
import type {
  ExecutorProfileId,
  LooptagEvent,
  ModelAliasState,
  TaskLooptags,
} from 'shared/types';

/** How often a visible card's looptags are refreshed: firings change them. */
const POLL_MS = 4000;

export const taskLooptagsKey = (taskId: string | undefined) => [
  'taskLooptags',
  taskId,
];
export const looptagEventsKey = (taskId: string | undefined) => [
  'looptagEvents',
  taskId,
];
export const modelAliasesKey = ['looptagModelAliases'];

/** A card's looptags, kept fresh while it is on screen. */
export function useTaskLooptags(taskId: string | undefined, enabled = true) {
  return useQuery<TaskLooptags>({
    queryKey: taskLooptagsKey(taskId),
    queryFn: () => looptagsApi.getForTask(taskId!),
    enabled: enabled && !!taskId,
    refetchInterval: POLL_MS,
  });
}

/** A card's looptag record. */
export function useLooptagEvents(taskId: string | undefined, enabled = true) {
  return useQuery<LooptagEvent[]>({
    queryKey: looptagEventsKey(taskId),
    queryFn: () => looptagsApi.getEvents(taskId!),
    enabled: enabled && !!taskId,
    refetchInterval: POLL_MS,
  });
}

/** Attach, detach and reorder; each returns the card's new looptags. */
export function useLooptagMutations(taskId: string | undefined) {
  const queryClient = useQueryClient();
  const onSuccess = (data: TaskLooptags) => {
    queryClient.setQueryData(taskLooptagsKey(taskId), data);
    queryClient.invalidateQueries({ queryKey: looptagEventsKey(taskId) });
  };
  const attach = useMutation({
    mutationFn: (name: string) =>
      looptagsApi.attach(taskId!, { name, position: null }),
    onSuccess,
  });
  const detach = useMutation({
    mutationFn: (name: string) => looptagsApi.detach(taskId!, name),
    onSuccess,
  });
  const move = useMutation({
    mutationFn: ({ name, position }: { name: string; position: number }) =>
      looptagsApi.move(taskId!, name, { position }),
    onSuccess,
  });
  return { attach, detach, move };
}

/** The model aliases, and any paused firing waiting for one. */
export function useModelAliases(enabled: boolean, poll = false) {
  return useQuery<ModelAliasState>({
    queryKey: modelAliasesKey,
    queryFn: () => looptagsApi.getModelAliases(),
    enabled,
    refetchInterval: poll ? 5000 : false,
  });
}

export function useSetModelAlias() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: ({
      alias,
      profile,
    }: {
      alias: string;
      profile: ExecutorProfileId | null;
    }) => looptagsApi.setModelAlias(alias, { profile }),
    onSuccess: (data) => {
      queryClient.setQueryData(modelAliasesKey, data);
      queryClient.invalidateQueries({ queryKey: ['taskLooptags'] });
    },
  });
}
