import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { Project } from 'shared/types';
import { projectsApi } from '@/lib/api';
import { applyOrder, moveId, sameOrder } from '@/utils/projectOrder';

export interface UseProjectReorderResult {
  /** `projects`, with any move still being saved already applied. */
  orderedProjects: Project[];
  /** Move `activeId` to `overId`'s position and save the new order. */
  moveProject: (activeId: string, overId: string) => void;
}

/**
 * Optimistic drag-and-drop ordering on top of the projects stream.
 *
 * A move shows immediately and is sent to the server. The local order is held
 * until the stream reflects it, then dropped so the stream is the source of
 * truth again. If the save fails, the local order is discarded — snapping the
 * cards back — and `onError` is called.
 */
export function useProjectReorder(
  projects: Project[],
  onError: (error: unknown) => void
): UseProjectReorderResult {
  const [pendingOrder, setPendingOrder] = useState<string[] | null>(null);
  // Only the latest save decides what happens to the local order: an older
  // one finishing late (either way) says nothing about the newest move.
  const latestRequest = useRef(0);
  const latestSaved = useRef(false);

  const orderedProjects = useMemo(
    () => (pendingOrder ? applyOrder(projects, pendingOrder) : projects),
    [projects, pendingOrder]
  );

  // Hand back to the stream once it has caught up. The server follows a save
  // with the full committed order, so after a successful save the next stream
  // update is authoritative even if it doesn't match (e.g. another tab
  // reordered at the same moment).
  useEffect(() => {
    if (!pendingOrder) return;
    const streamed = projects.map((p) => p.id);
    const wanted = orderedProjects.map((p) => p.id);
    if (latestSaved.current || sameOrder(streamed, wanted)) {
      setPendingOrder(null);
    }
  }, [projects, pendingOrder, orderedProjects]);

  const moveProject = useCallback(
    (activeId: string, overId: string) => {
      const current = orderedProjects.map((p) => p.id);
      const next = moveId(current, activeId, overId);
      if (next === current) return;

      const request = ++latestRequest.current;
      latestSaved.current = false;
      setPendingOrder(next);

      projectsApi.reorder(next).then(
        () => {
          if (request === latestRequest.current) latestSaved.current = true;
        },
        (error: unknown) => {
          if (request !== latestRequest.current) return;
          setPendingOrder(null);
          onError(error);
        }
      );
    },
    [orderedProjects, onError]
  );

  return { orderedProjects, moveProject };
}
