import { act, cleanup, renderHook } from '@testing-library/react';
import { useEffect, useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// Stands in for the server: the draft (scratch) store with its live stream,
// and the follow-up endpoint, which deletes the draft once the agent starts.
const server = vi.hoisted(() => {
  const listeners = new Set<(draft: string | undefined) => void>();
  const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
  const state = {
    draft: undefined as string | undefined,
    spawnMs: 1000,
    followUpFails: false,
    listeners,
    publish: () => listeners.forEach((l) => l(state.draft)),
    async saveDraft(message: string) {
      await sleep(20);
      state.draft = message;
      state.publish();
    },
    async followUp() {
      await sleep(state.spawnMs); // start the agent
      if (state.followUpFails) throw new Error('spawn failed');
      state.draft = undefined;
      state.publish();
      await sleep(30); // response on its way back
      return {};
    },
  };
  return state;
});

vi.mock('@/lib/api', () => ({
  sessionsApi: { followUp: () => server.followUp() },
}));

import { BaseCodingAgent } from 'shared/types';
import { useFollowUpSend } from '@/hooks/useFollowUpSend';
import { useDraftSaver } from './useDraftSaver';
import { useFollowUpDraft } from './useFollowUpDraft';

// The same wiring as TaskFollowUpSection, minus the UI
function useFollowUpBox() {
  const [remote, setRemote] = useState(server.draft);
  useEffect(() => {
    server.listeners.add(setRemote);
    return () => void server.listeners.delete(setRemote);
  }, []);
  const [isFocused, setIsFocused] = useState(true);
  const draft = useFollowUpDraft({
    remoteMessage: remote,
    isRemoteLoading: false,
    isFocused,
  });
  const saver = useDraftSaver(server.saveDraft, 500);
  const send = useFollowUpSend({
    sessionId: 'session',
    message: draft.message,
    conflictMarkdown: null,
    reviewMarkdown: '',
    executor: BaseCodingAgent.CLAUDE_CODE,
    variant: null,
    clearComments: () => {},
    onBeforeSend: () => saver.flush(draft.message),
    onAfterSendCleanup: () => draft.resetMessage(''),
  });
  return {
    message: draft.message,
    type: (value: string) => {
      draft.editMessage(value);
      saver.schedule(value);
    },
    tabAway: () => setIsFocused(false),
    send: send.onSendFollowUp,
    error: send.followUpError,
  };
}

const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

beforeEach(() => {
  vi.useFakeTimers();
  server.draft = undefined;
  server.spawnMs = 1000;
  server.followUpFails = false;
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('follow-up draft + send', () => {
  // Typed at 0, sent at 100, debounced save due at 500: one of these spawn
  // times puts the server's draft deletion just before the save lands
  it.each([50, 200, 390, 1000])(
    'does not bring the message back after a quick Tab, Enter (spawn %ims)',
    async (spawnMs) => {
      server.spawnMs = spawnMs;
      const { result } = renderHook(useFollowUpBox);
      act(() => result.current.type('fix the bug'));
      await advance(100); // well inside the save debounce
      act(() => result.current.tabAway());
      act(() => void result.current.send());

      await advance(5000);
      expect(server.draft).toBeUndefined();
      expect(result.current.message).toBe('');
    }
  );

  it('keeps the draft, locally and saved, if the send fails', async () => {
    server.followUpFails = true;
    const { result } = renderHook(useFollowUpBox);
    act(() => result.current.type('fix the bug'));
    act(() => result.current.tabAway());
    act(() => void result.current.send());

    await advance(5000);
    expect(result.current.error).toContain('spawn failed');
    expect(result.current.message).toBe('fix the bug');
    expect(server.draft).toBe('fix the bug');
  });
});
