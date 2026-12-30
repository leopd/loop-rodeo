import { createElement, type ReactNode } from 'react';
import { renderHook, act, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { describe, expect, it, vi } from 'vitest';
import type { Session } from 'shared/types';
import type { WorkspaceWithSession } from '@/types/attempt';

const sessions = vi.hoisted(() => ({ list: [] as Session[] }));

vi.mock('@/lib/api', () => ({
  sessionsApi: { getByWorkspace: async () => sessions.list },
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ config: { looptags_enabled: true } }),
}));

import { useLooptagSessionView } from './useLooptagSessionView';

function session(id: string, looptag: string | null): Session {
  return {
    id,
    workspace_id: 'w',
    executor: 'CLAUDE_CODE',
    looptag_name: looptag,
    looptag_attachment_id: null,
    created_at: '2026-12-29T00:00:00Z',
    updated_at: '2026-12-29T00:00:00Z',
  };
}

const attempt = {
  id: 'w',
  session: session('m', null),
} as WorkspaceWithSession;

function wrapper({ children }: { children: ReactNode }) {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return createElement(QueryClientProvider, { client }, children);
}

describe('useLooptagSessionView', () => {
  it('shows the main agent until a looptag agent is picked, then swaps the session', async () => {
    sessions.list = [session('m', null), session('s1', 'review')];
    const { result } = renderHook(() => useLooptagSessionView(attempt), {
      wrapper,
    });
    expect(result.current.viewAttempt?.session?.id).toBe('m');
    expect(result.current.viewedLooptag).toBeNull();

    await waitFor(() => expect(result.current.sessions).toHaveLength(2));
    act(() => result.current.selectSession('s1'));
    expect(result.current.viewAttempt?.session?.id).toBe('s1');
    expect(result.current.viewedLooptag).toBe('review');
    expect(result.current.selectedSessionId).toBe('s1');
    // The workspace itself is unchanged.
    expect(result.current.viewAttempt?.id).toBe('w');

    act(() => result.current.selectSession(undefined));
    expect(result.current.viewAttempt?.session?.id).toBe('m');
  });
});
