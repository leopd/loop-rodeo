import { useCallback, useEffect, useRef } from 'react';

/**
 * Debounced, strictly ordered saves of a server-side draft.
 *
 * Saves run one at a time in the order they were issued, and `flush` resolves
 * only once every earlier save has landed. Call it before any request whose
 * server-side effects must come after the draft, such as sending the message,
 * which deletes the draft. Otherwise a debounced save that fires while the
 * send is in flight recreates the draft the send just deleted, and the sent
 * message reappears in the editor.
 */
export function useDraftSaver<T>(
  save: (value: T) => Promise<void>,
  delay: number
) {
  const saveRef = useRef(save);
  useEffect(() => {
    saveRef.current = save;
  }, [save]);

  const timeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  // Tail of the chain of issued saves
  const chainRef = useRef<Promise<void>>(Promise.resolve());

  const cancel = useCallback(() => {
    if (timeoutRef.current) {
      clearTimeout(timeoutRef.current);
      timeoutRef.current = null;
    }
  }, []);

  const enqueue = useCallback((value: T) => {
    const next = chainRef.current
      .then(() => saveRef.current(value))
      .catch((e) => console.error('Failed to save draft', e));
    chainRef.current = next;
    return next;
  }, []);

  // Save after `delay` ms without further calls
  const schedule = useCallback(
    (value: T) => {
      cancel();
      timeoutRef.current = setTimeout(() => {
        timeoutRef.current = null;
        enqueue(value);
      }, delay);
    },
    [cancel, enqueue, delay]
  );

  // Save now, superseding any scheduled save; resolves when all saves landed
  const flush = useCallback(
    (value: T) => {
      cancel();
      return enqueue(value);
    },
    [cancel, enqueue]
  );

  useEffect(() => cancel, [cancel]);

  return { schedule, flush, cancel };
}
