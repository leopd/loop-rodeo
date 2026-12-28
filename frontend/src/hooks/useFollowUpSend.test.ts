import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, renderHook } from '@testing-library/react';
import { BaseCodingAgent } from 'shared/types';
import { useFollowUpSend } from './useFollowUpSend';

const fetchMock = vi.fn();

beforeEach(() => {
  vi.stubGlobal('fetch', fetchMock);
  fetchMock.mockImplementation(
    async () => new Response(JSON.stringify({ success: true, data: {} }))
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  fetchMock.mockReset();
});

type Args = Parameters<typeof useFollowUpSend>[0];

function mount(overrides: Partial<Args> = {}) {
  const args: Args = {
    sessionId: 's1',
    message: '  please continue  ',
    conflictMarkdown: null,
    reviewMarkdown: '',
    executor: BaseCodingAgent.CLAUDE_CODE,
    variant: 'PLAN',
    clearComments: vi.fn(),
    clearClickedElements: vi.fn(),
    onAfterSendCleanup: vi.fn(),
    ...overrides,
  };
  const hook = renderHook(() => useFollowUpSend(args));
  return { ...hook, args };
}

const sentBody = () => JSON.parse(fetchMock.mock.calls[0][1].body);

describe('useFollowUpSend', () => {
  it('sends the message with the chosen executor, then cleans up', async () => {
    const order: string[] = [];
    const onBeforeSend = vi.fn(async () => {
      order.push('before');
    });
    fetchMock.mockImplementation(async () => {
      order.push('fetch');
      return new Response(JSON.stringify({ success: true, data: {} }));
    });
    const { result, args } = mount({ onBeforeSend });
    await act(() => result.current.onSendFollowUp());

    expect(order).toEqual(['before', 'fetch']);
    expect(fetchMock.mock.calls[0][0]).toBe('/api/sessions/s1/follow-up');
    expect(sentBody()).toEqual({
      prompt: 'please continue',
      executor_profile_id: { executor: 'CLAUDE_CODE', variant: 'PLAN' },
      retry_process_id: null,
      force_when_dirty: null,
      perform_git_reset: null,
    });
    expect(args.clearComments).toHaveBeenCalled();
    expect(args.clearClickedElements).toHaveBeenCalled();
    expect(args.onAfterSendCleanup).toHaveBeenCalled();
    expect(result.current.isSendingFollowUp).toBe(false);
    expect(result.current.followUpError).toBeNull();
  });

  it('puts conflict, clicked-element and review context before the message', async () => {
    const { result } = mount({
      conflictMarkdown: 'CONFLICTS',
      clickedMarkdown: ' CLICKED ',
      reviewMarkdown: ' REVIEW ',
      message: 'msg',
    });
    await act(() => result.current.onSendFollowUp());
    expect(sentBody().prompt).toBe('CONFLICTS\n\nCLICKED\n\nREVIEW\n\nmsg');
  });

  it('sends review comments alone when there is no message', async () => {
    const { result } = mount({ message: '', reviewMarkdown: 'REVIEW' });
    await act(() => result.current.onSendFollowUp());
    expect(sentBody().prompt).toBe('REVIEW');
  });

  it('sends a slash command bare and keeps the pending comments', async () => {
    const { result, args } = mount({
      message: '/compact',
      reviewMarkdown: 'REVIEW',
    });
    await act(() => result.current.onSendFollowUp());
    expect(sentBody().prompt).toBe('/compact');
    expect(args.clearComments).not.toHaveBeenCalled();
    expect(args.onAfterSendCleanup).toHaveBeenCalled();
  });

  it.each([
    ['no session', { sessionId: undefined }],
    ['no executor', { executor: null }],
    ['nothing to send', { message: '   ' }],
  ])('sends nothing with %s', async (_name, overrides) => {
    const { result } = mount(overrides);
    await act(() => result.current.onSendFollowUp());
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it('shows a failure and keeps the draft', async () => {
    fetchMock.mockImplementation(
      async () =>
        new Response(JSON.stringify({ success: false, message: 'busy' }), {
          status: 409,
        })
    );
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const { result, args } = mount();
    await act(() => result.current.onSendFollowUp());
    expect(result.current.followUpError).toBe(
      'Failed to start follow-up execution: busy'
    );
    expect(args.clearComments).not.toHaveBeenCalled();
    expect(args.onAfterSendCleanup).not.toHaveBeenCalled();
    expect(result.current.isSendingFollowUp).toBe(false);

    act(() => result.current.setFollowUpError(null));
    expect(result.current.followUpError).toBeNull();
  });

  it('is "sending" while the request is in flight', async () => {
    let release!: (r: Response) => void;
    fetchMock.mockReturnValue(new Promise<Response>((r) => (release = r)));
    const { result } = mount();
    let done!: Promise<void>;
    act(() => {
      done = result.current.onSendFollowUp();
    });
    await vi.waitFor(() => expect(fetchMock).toHaveBeenCalled());
    expect(result.current.isSendingFollowUp).toBe(true);
    await act(async () => {
      release(new Response(JSON.stringify({ success: true, data: {} })));
      await done;
    });
    expect(result.current.isSendingFollowUp).toBe(false);
  });
});
