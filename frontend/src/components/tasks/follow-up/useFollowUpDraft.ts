import { useCallback, useEffect, useRef, useState } from 'react';

type Options = {
  /** Message from the server-side draft (scratch); undefined if none. */
  remoteMessage: string | undefined;
  isRemoteLoading: boolean;
  /** Whether the editor currently has focus. */
  isFocused: boolean;
};

/**
 * Local follow-up message backed by a debounced server-side draft.
 *
 * The draft lags the editor by the save debounce plus a round trip, so it
 * must never overwrite an edit it hasn't caught up with yet — otherwise
 * moving focus out of the editor (e.g. Tab to the Send button) reverts the
 * last few hundred milliseconds of typing. A pending edit is considered saved
 * once the draft echoes it back, or when the caller says so via `markSaved`.
 */
export function useFollowUpDraft({
  remoteMessage,
  isRemoteLoading,
  isFocused,
}: Options) {
  const [message, setMessage] = useState('');
  // Latest local edit the remote draft hasn't echoed back yet
  const unsavedRef = useRef<string | null>(null);

  // A user edit: shown immediately, protected until the draft catches up
  const editMessage = useCallback(
    (next: string | ((prev: string) => string)) => {
      setMessage((prev) => {
        const value = typeof next === 'function' ? next(prev) : next;
        unsavedRef.current = value;
        return value;
      });
    },
    []
  );

  // Replace the message outright, discarding any unsaved edit
  const resetMessage = useCallback((value: string) => {
    unsavedRef.current = null;
    setMessage(value);
  }, []);

  // The current message has been persisted (or deliberately abandoned)
  const markSaved = useCallback(() => {
    unsavedRef.current = null;
  }, []);

  // Adopt the remote draft unless a local edit is still in flight
  const syncFromRemote = useCallback((remote: string) => {
    if (unsavedRef.current !== null) {
      if (unsavedRef.current === remote) unsavedRef.current = null;
      return;
    }
    setMessage(remote);
  }, []);

  useEffect(() => {
    if (isRemoteLoading) return;
    const remote = remoteMessage ?? '';
    if (isFocused) {
      // Don't overwrite while the user is typing, but notice the echo
      if (unsavedRef.current === remote) unsavedRef.current = null;
      return;
    }
    syncFromRemote(remote);
  }, [isRemoteLoading, remoteMessage, isFocused, syncFromRemote]);

  return { message, editMessage, resetMessage, markSaved, syncFromRemote };
}
