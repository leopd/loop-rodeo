import { useEffect, useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { sessionsApi } from '@/lib/api';
import { useUserSystem } from '@/components/ConfigProvider';
import type { Session } from 'shared/types';
import type { WorkspaceWithSession } from '@/types/attempt';

/**
 * Which conversation of an attempt is on screen: the main agent's (the
 * default) or one looptag agent's. Returns the attempt with its `session`
 * swapped for the chosen one, so the conversation view, the follow-up box and
 * the process stream all follow the choice.
 */
export function useLooptagSessionView(
  attempt: WorkspaceWithSession | undefined
) {
  const { config } = useUserSystem();
  const enabled = config?.looptags_enabled ?? false;
  const attemptId = attempt?.id;
  const [selectedSessionId, setSelectedSessionId] = useState<
    string | undefined
  >(undefined);

  // A different attempt starts on its main agent.
  useEffect(() => {
    setSelectedSessionId(undefined);
  }, [attemptId]);

  const { data: sessions = [] } = useQuery<Session[]>({
    queryKey: ['workspaceSessions', attemptId],
    queryFn: () => sessionsApi.getByWorkspace(attemptId!),
    enabled: enabled && !!attemptId,
    // New looptag agents appear as hooks fire.
    refetchInterval: 4000,
  });

  const viewAttempt = useMemo(() => {
    if (!attempt || !selectedSessionId) return attempt;
    const session = sessions.find((s) => s.id === selectedSessionId);
    return session ? { ...attempt, session } : attempt;
  }, [attempt, sessions, selectedSessionId]);

  const viewedLooptag =
    viewAttempt && viewAttempt.session?.looptag_name
      ? viewAttempt.session.looptag_name
      : null;

  return {
    sessions,
    selectedSessionId: viewedLooptag ? selectedSessionId : undefined,
    selectSession: setSelectedSessionId,
    viewAttempt,
    viewedLooptag,
  };
}
