import { useCallback } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { scheduleApi } from '@/lib/api';
import type { ExecutorProfileId, ScheduledFollowUp } from 'shared/types';

export const SCHEDULED_FOLLOW_UP_KEY = 'scheduled-follow-up';

/**
 * Manage the follow-up message scheduled to be sent to a session at a future
 * time. The schedule lives on the server, so it fires with the browser closed.
 */
export function useScheduledFollowUp(sessionId: string | undefined) {
  const queryClient = useQueryClient();
  const queryKey = [SCHEDULED_FOLLOW_UP_KEY, sessionId];

  const { data: scheduled = null, refetch } =
    useQuery<ScheduledFollowUp | null>({
      queryKey,
      queryFn: () => scheduleApi.get(sessionId!),
      enabled: !!sessionId,
      // The server sends (or fails) on its own clock; poll so a pending
      // schedule here notices without a page reload.
      refetchInterval: (query) => (query.state.data ? 5000 : false),
    });

  const onSuccess = (next: ScheduledFollowUp | null) => {
    queryClient.setQueryData(queryKey, next);
  };

  const scheduleMutation = useMutation({
    mutationFn: (data: {
      prompt: string;
      executor_profile_id: ExecutorProfileId;
      scheduled_for: string;
    }) => scheduleApi.schedule(sessionId!, data),
    onSuccess,
  });

  const cancelMutation = useMutation({
    mutationFn: () => scheduleApi.cancel(sessionId!),
    onSuccess,
  });

  const schedule = useCallback(
    async (
      prompt: string,
      executorProfileId: ExecutorProfileId,
      scheduledFor: Date
    ) => {
      if (!sessionId) return;
      await scheduleMutation.mutateAsync({
        prompt,
        executor_profile_id: executorProfileId,
        scheduled_for: scheduledFor.toISOString(),
      });
    },
    [sessionId, scheduleMutation]
  );

  const cancel = useCallback(async () => {
    if (!sessionId) return;
    await cancelMutation.mutateAsync();
  }, [sessionId, cancelMutation]);

  return {
    scheduled,
    isScheduleLoading: scheduleMutation.isPending || cancelMutation.isPending,
    schedule,
    cancel,
    /** Fire-and-forget cancel for use inside event handlers. */
    cancelInBackground: () => cancelMutation.mutate(),
    refresh: refetch,
  };
}
