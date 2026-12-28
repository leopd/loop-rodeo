import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook, waitFor } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { BaseCodingAgent } from 'shared/types';
import { makeQueryClient } from '@/test/render';
import { useScheduledFollowUp } from './useScheduledFollowUp';

const fetchMock = vi.fn();
const ok = (data: unknown) =>
  new Response(JSON.stringify({ success: true, data }));

const pending = {
  session_id: 's1',
  prompt: 'later',
  scheduled_for: '2027-01-01T09:00:00.000Z',
};
const ep = { executor: BaseCodingAgent.CLAUDE_CODE, variant: null };

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

function mount(sessionId: string | undefined) {
  const client = makeQueryClient();
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client }, children);
  const hook = renderHook(() => useScheduledFollowUp(sessionId), { wrapper });
  const loaded = () =>
    waitFor(() =>
      expect(
        client.getQueryState(['scheduled-follow-up', sessionId])?.status
      ).toBe('success')
    );
  return { ...hook, loaded };
}

const calls = () =>
  fetchMock.mock.calls.map(([url, init]) => `${init?.method ?? 'GET'} ${url}`);

describe('useScheduledFollowUp', () => {
  it('loads the schedule for the session', async () => {
    fetchMock.mockImplementation(async () => ok(pending));
    const { result } = mount('s1');
    await waitFor(() => expect(result.current.scheduled).toEqual(pending));
    expect(calls()).toEqual(['GET /api/sessions/s1/schedule']);
  });

  it('schedules and cancels, updating what it shows from the reply', async () => {
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) =>
      ok(init?.method === 'PUT' ? pending : null)
    );
    const { result, loaded } = mount('s1');
    await loaded();
    expect(result.current.scheduled).toBeNull();

    await act(() =>
      result.current.schedule('later', ep, new Date(pending.scheduled_for))
    );
    await waitFor(() => expect(result.current.scheduled).toEqual(pending));
    expect(JSON.parse(fetchMock.mock.calls[1][1].body)).toEqual({
      prompt: 'later',
      executor_profile_id: ep,
      scheduled_for: pending.scheduled_for,
    });

    await act(() => result.current.cancel());
    await waitFor(() => expect(result.current.scheduled).toBeNull());
    expect(calls()).toEqual([
      'GET /api/sessions/s1/schedule',
      'PUT /api/sessions/s1/schedule',
      'DELETE /api/sessions/s1/schedule',
    ]);
  });

  it('cancels in the background too', async () => {
    fetchMock.mockImplementation(async () => ok(null));
    const { result } = mount('s1');
    act(() => result.current.cancelInBackground());
    await waitFor(() =>
      expect(calls()).toContain('DELETE /api/sessions/s1/schedule')
    );
  });

  it('polls while something is scheduled', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    fetchMock.mockImplementation(async () => ok(pending));
    const { result } = mount('s1');
    await waitFor(() => expect(result.current.scheduled).toEqual(pending));
    const before = fetchMock.mock.calls.length;
    await act(() => vi.advanceTimersByTimeAsync(5000));
    expect(fetchMock.mock.calls.length).toBeGreaterThan(before);
  });

  it('does not poll when nothing is scheduled', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    fetchMock.mockImplementation(async () => ok(null));
    mount('s1');
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    await act(() => vi.advanceTimersByTimeAsync(20_000));
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it('does nothing without a session', async () => {
    const { result } = mount(undefined);
    await act(() => result.current.schedule('x', ep, new Date()));
    await act(() => result.current.cancel());
    expect(fetchMock).not.toHaveBeenCalled();
    expect(result.current.scheduled).toBeNull();
  });
});
