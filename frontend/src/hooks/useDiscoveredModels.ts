import { useQuery } from '@tanstack/react-query';
import type { DiscoveredModelInfo } from 'shared/types';
import { configApi } from '@/lib/api';

export const DISCOVERED_MODELS_QUERY_KEY = ['discoveredModels'];

/**
 * Models reported by the installed agents at runtime.
 *
 * The backend synthesizes these into profile variants, so the profiles response
 * already lists them; this only supplies the display metadata (agent-supplied
 * labels, descriptions, provider prefixes) that the searchable selector uses.
 *
 * Discovery refreshes in the background at startup, so this is deliberately
 * cheap to call and stale-tolerant — an empty result just means every variant
 * renders from its static key.
 */
export function useDiscoveredModels() {
  const { data } = useQuery<DiscoveredModelInfo[]>({
    queryKey: DISCOVERED_MODELS_QUERY_KEY,
    queryFn: configApi.getDiscoveredModels,
    staleTime: 5 * 60 * 1000,
    // Never block or error the selector on this: it is purely additive.
    retry: false,
    placeholderData: [],
  });

  return data ?? [];
}
