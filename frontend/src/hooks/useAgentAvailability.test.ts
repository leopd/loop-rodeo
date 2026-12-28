import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, renderHook, waitFor } from '@testing-library/react';
import { BaseCodingAgent } from 'shared/types';
import { useAgentAvailability } from './useAgentAvailability';

const fetchMock = vi.fn();
const ok = (data: unknown) =>
  new Response(JSON.stringify({ success: true, data }));

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

describe('useAgentAvailability', () => {
  it('is null with no agent', () => {
    const { result } = renderHook(() => useAgentAvailability(null));
    expect(result.current).toBeNull();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it.each([
    ['LOGIN_DETECTED', 'login_detected'],
    ['INSTALLATION_FOUND', 'installation_found'],
    ['NOT_FOUND', 'not_found'],
  ])('maps %s to %s', async (type, status) => {
    fetchMock.mockResolvedValue(ok({ type, last_auth_timestamp: 0 }));
    const { result } = renderHook(() =>
      useAgentAvailability(BaseCodingAgent.CLAUDE_CODE)
    );
    expect(result.current).toEqual({ status: 'checking' });
    await waitFor(() => expect(result.current).toEqual({ status }));
    expect(fetchMock.mock.calls[0][0]).toBe(
      '/api/agents/check-availability?executor=CLAUDE_CODE'
    );
  });

  it('goes back to unknown when the check fails', async () => {
    fetchMock.mockResolvedValue(new Response('{}', { status: 500 }));
    const { result } = renderHook(() =>
      useAgentAvailability(BaseCodingAgent.CODEX)
    );
    await waitFor(() => expect(result.current).toBeNull());
    expect(fetchMock).toHaveBeenCalled();
  });

  // BUG: nothing discards a check that finishes after the agent has changed.
  // Picking agent A then quickly B, with A's check answering last, leaves
  // A's result showing for B. useEditorAvailability has the same pattern.
  it.skip('shows the result for the agent selected now, not a slower earlier one', async () => {
    let answerA!: (r: Response) => void;
    fetchMock.mockImplementation((url: string) =>
      url.includes('CLAUDE_CODE')
        ? new Promise<Response>((r) => (answerA = r))
        : Promise.resolve(ok({ type: 'NOT_FOUND' }))
    );
    const { result, rerender } = renderHook(
      ({ agent }) => useAgentAvailability(agent),
      { initialProps: { agent: BaseCodingAgent.CLAUDE_CODE } }
    );
    rerender({ agent: BaseCodingAgent.CODEX });
    await waitFor(() =>
      expect(result.current).toEqual({ status: 'not_found' })
    );

    answerA(ok({ type: 'LOGIN_DETECTED', last_auth_timestamp: 0 }));
    await new Promise((r) => setTimeout(r, 10));
    expect(result.current).toEqual({ status: 'not_found' });
  });
});
