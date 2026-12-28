import { useEffect, useState } from 'react';
import { BaseCodingAgent } from 'shared/types';
import { configApi } from '../lib/api';

export type AgentAvailabilityState =
  | { status: 'checking' }
  | { status: 'login_detected' }
  | { status: 'installation_found' }
  | { status: 'not_found' }
  | null;

export function useAgentAvailability(
  agent: BaseCodingAgent | null | undefined
): AgentAvailabilityState {
  const [availability, setAvailability] =
    useState<AgentAvailabilityState>(null);

  useEffect(() => {
    if (!agent) {
      setAvailability(null);
      return;
    }

    // A check that answers after the selection changed is discarded.
    let cancelled = false;

    const checkAvailability = async () => {
      setAvailability({ status: 'checking' });
      try {
        const info = await configApi.checkAgentAvailability(agent);
        if (cancelled) return;

        // Map backend enum to frontend state
        switch (info.type) {
          case 'LOGIN_DETECTED':
            setAvailability({ status: 'login_detected' });
            break;
          case 'INSTALLATION_FOUND':
            setAvailability({ status: 'installation_found' });
            break;
          case 'NOT_FOUND':
            setAvailability({ status: 'not_found' });
            break;
        }
      } catch (error) {
        if (cancelled) return;
        console.error('Failed to check agent availability:', error);
        setAvailability(null);
      }
    };

    checkAvailability();
    return () => {
      cancelled = true;
    };
  }, [agent]);

  return availability;
}
