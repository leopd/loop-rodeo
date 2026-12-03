import { useCallback, useEffect, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { DiscoveryEvent } from 'shared/types';
import { configApi } from '@/lib/api';
import { DISCOVERED_MODELS_QUERY_KEY } from '@/hooks/useDiscoveredModels';
import {
  applyDiscoveryEvent,
  endRunOnDisconnect,
  initialDiscoveryRunState,
  startRun,
  type DiscoveryRunState,
} from '@/utils/modelDiscovery';

/**
 * Drives a manual model-discovery run.
 *
 * Opening the socket starts the probe; the server narrates it and ends with a
 * summary. Nothing is written to disk or made selectable until `accept` is
 * called, so the user sees what happened before committing to it.
 */
export function useModelDiscoveryRun() {
  const queryClient = useQueryClient();
  const [state, setState] = useState<DiscoveryRunState>(
    initialDiscoveryRunState
  );
  const [isCommitting, setIsCommitting] = useState(false);
  const socketRef = useRef<WebSocket | null>(null);

  const closeSocket = useCallback(() => {
    socketRef.current?.close();
    socketRef.current = null;
  }, []);

  // Don't leave a probe streaming into a dead component.
  useEffect(() => closeSocket, [closeSocket]);

  const start = useCallback(() => {
    closeSocket();
    setState(startRun());

    const url = new URL(
      configApi.getModelDiscoveryStreamUrl(),
      window.location.href
    );
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:';

    const socket = new WebSocket(url.toString());
    socketRef.current = socket;

    socket.onmessage = (message) => {
      let event: DiscoveryEvent;
      try {
        event = JSON.parse(message.data as string) as DiscoveryEvent;
      } catch {
        return;
      }
      setState((previous) => applyDiscoveryEvent(previous, event));
    };

    socket.onclose = () => {
      socketRef.current = null;
      setState(endRunOnDisconnect);
    };
    socket.onerror = () => {
      setState(endRunOnDisconnect);
    };
  }, [closeSocket]);

  /** Accept the pending run: back up the old file and apply the new one. */
  const accept = useCallback(async () => {
    const runId = state.summary?.run_id;
    if (!runId) return;
    setIsCommitting(true);
    try {
      const applied = await configApi.applyDiscoveredModels(runId);
      setState((previous) => ({
        ...previous,
        phase: 'idle',
        summary: null,
        log: [
          ...previous.log,
          {
            id: previous.log.length,
            level: 'info',
            message: applied.backup_path
              ? `Applied. Previous model list saved to ${applied.backup_path}`
              : 'Applied.',
          },
        ],
      }));
      // Everything that renders a model list has to be refetched here, or the
      // newly applied models stay invisible until the user reloads the page.
      // `user-system` is the important one: the variant selector reads its
      // executors, and it is cached for five minutes.
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ['user-system'] }),
        queryClient.invalidateQueries({
          queryKey: DISCOVERED_MODELS_QUERY_KEY,
        }),
        queryClient.invalidateQueries({ queryKey: ['profiles'] }),
      ]);
    } catch (error) {
      setState((previous) => ({
        ...previous,
        phase: 'failed',
        error: error instanceof Error ? error.message : String(error),
      }));
    } finally {
      setIsCommitting(false);
    }
  }, [queryClient, state.summary?.run_id]);

  /** Discard the pending run. Disk and the live config are untouched either way. */
  const discard = useCallback(async () => {
    const runId = state.summary?.run_id;
    setIsCommitting(true);
    try {
      if (runId) {
        await configApi.discardDiscoveredModels(runId);
      }
    } catch {
      // Discarding is advisory: the run is dropped on the next one regardless.
    } finally {
      setIsCommitting(false);
      setState(initialDiscoveryRunState);
    }
  }, [state.summary?.run_id]);

  return { ...state, isCommitting, start, accept, discard };
}
