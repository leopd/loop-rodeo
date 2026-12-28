import { createElement, type ReactNode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { BaseCodingAgent } from 'shared/types';
import { makeQueryClient } from '@/test/render';
import { RestoreLogsDialog } from '@/components/dialogs';
import { useRetryProcess } from './useRetryProcess';

vi.mock('@/components/dialogs', () => ({
  RestoreLogsDialog: { show: vi.fn() },
}));

const fetchMock = vi.fn();
const show = vi.mocked(RestoreLogsDialog.show);

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  vi.spyOn(console, 'error').mockImplementation(() => {});
  fetchMock.mockImplementation(
    async () => new Response(JSON.stringify({ success: true, data: {} }))
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
  show.mockReset();
});

function mount() {
  const onSuccess = vi.fn();
  const onError = vi.fn();
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: makeQueryClient() }, children);
  const hook = renderHook(() => useRetryProcess('s1', onSuccess, onError), {
    wrapper,
  });
  const retry = () =>
    act(async () => {
      await hook.result.current
        .mutateAsync({
          message: 'try again',
          executor: BaseCodingAgent.CODEX,
          variant: null,
          executionProcessId: 'p1',
          branchStatus: undefined,
          processes: [],
        })
        .catch(() => {});
    });
  return { ...hook, retry, onSuccess, onError };
}

describe('useRetryProcess', () => {
  it('asks first, then retries from the chosen process', async () => {
    show.mockResolvedValue({
      action: 'confirmed',
      performGitReset: false,
      forceWhenDirty: true,
    });
    const { retry, onSuccess, onError } = mount();
    await retry();

    expect(show).toHaveBeenCalledWith({
      executionProcessId: 'p1',
      branchStatus: undefined,
      processes: [],
    });
    expect(fetchMock.mock.calls[0][0]).toBe('/api/sessions/s1/follow-up');
    expect(JSON.parse(fetchMock.mock.calls[0][1].body)).toEqual({
      prompt: 'try again',
      executor_profile_id: { executor: 'CODEX', variant: null },
      retry_process_id: 'p1',
      force_when_dirty: true,
      perform_git_reset: false,
    });
    expect(onSuccess).toHaveBeenCalled();
    expect(onError).not.toHaveBeenCalled();
  });

  it('resets git and does not force by default', async () => {
    show.mockResolvedValue({ action: 'confirmed' });
    const { retry } = mount();
    await retry();
    const body = JSON.parse(fetchMock.mock.calls[0][1].body);
    expect(body.perform_git_reset).toBe(true);
    expect(body.force_when_dirty).toBe(false);
  });

  it.each([
    ['cancelled', () => show.mockResolvedValue({ action: 'canceled' })],
    ['dismissed', () => show.mockRejectedValue(new Error('closed'))],
  ])('sends nothing and reports nothing when %s', async (_name, arrange) => {
    arrange();
    const { retry, onSuccess, onError } = mount();
    await retry();
    expect(fetchMock).not.toHaveBeenCalled();
    expect(onSuccess).not.toHaveBeenCalled();
    expect(onError).not.toHaveBeenCalled();
  });

  it('reports a failed request', async () => {
    show.mockResolvedValue({ action: 'confirmed' });
    fetchMock.mockImplementation(
      async () =>
        new Response(JSON.stringify({ success: false, message: 'nope' }), {
          status: 500,
        })
    );
    const { retry, onError } = mount();
    await retry();
    expect(onError).toHaveBeenCalledWith(
      expect.objectContaining({ message: 'nope' })
    );
  });
});
