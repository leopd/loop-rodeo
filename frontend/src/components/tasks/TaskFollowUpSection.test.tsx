import type { ReactNode } from 'react';
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { makeTask } from '@/test/fixtures';
import { installMatchMedia, type FakeMatchMedia } from '@/test/matchMedia';
import { PHONE_QUERY } from '@/hooks/useIsPhone';
import type { Session } from 'shared/types';

// What's under test is how the follow-up box arranges itself on a phone and
// on a wide screen, across the states it can be in. The section's own draft
// handling, the composer layout and the media query run for real; the data
// it reads (execution state, queue, schedule) and the heavyweight widgets
// (rich-text editor, model picker) are stood in for.
const state = vi.hoisted(() => ({
  isAttemptRunning: false,
  scheduled: null as null | { scheduled_for: string; last_error: null },
  queue: { status: 'empty' } as
    | { status: 'empty' }
    | { status: 'queued'; message: { data: { message: string } } },
  draft: '' as string,
  followUpError: null as string | null,
  onSendFollowUp: vi.fn(),
  stopExecution: vi.fn(),
  cancelQueue: vi.fn(),
}));

// The real English strings, so buttons are found by the names users see and
// a key missing from the locale file shows up as a failure.
vi.mock('react-i18next', async () => {
  const { default: en } = await import('@/i18n/locales/en/tasks.json');
  const lookup = (key: string) =>
    key
      .split('.')
      .reduce<unknown>(
        (node, part) => (node as Record<string, unknown> | undefined)?.[part],
        en
      );
  return {
    useTranslation: () => ({
      t: (key: string) => {
        const found = lookup(key);
        return typeof found === 'string' ? found : key;
      },
    }),
  };
});
vi.mock('react-hotkeys-hook', () => ({
  useHotkeysContext: () => ({ enableScope: vi.fn(), disableScope: vi.fn() }),
}));
vi.mock('@/keyboard', () => ({
  useKeySubmitFollowUp: () => {},
  Scope: { FOLLOW_UP: 'follow-up', FOLLOW_UP_READY: 'follow-up-ready' },
}));
vi.mock('@/hooks', () => ({
  useBranchStatus: () => ({ data: undefined, refetch: vi.fn() }),
}));
vi.mock('@/hooks/useAttemptRepo', () => ({
  useAttemptRepo: () => ({ repos: [] }),
}));
vi.mock('@/hooks/useAttemptExecution', () => ({
  useAttemptExecution: () => ({
    isAttemptRunning: state.isAttemptRunning,
    stopExecution: state.stopExecution,
    isStopping: false,
    processes: [{ id: 'process-1' }],
  }),
}));
vi.mock('@/hooks/useBackgroundProcesses', () => ({
  useBackgroundProcesses: () => ({
    processes: [],
    stopping: false,
    stop: vi.fn(),
  }),
}));
vi.mock('@/hooks/useAttemptBranch', () => ({
  useAttemptBranch: () => ({ branch: 'lr/1234-fix', refetch: vi.fn() }),
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ profiles: { CLAUDE_CODE: { DEFAULT: {} } } }),
}));
vi.mock('@/contexts/ReviewProvider', () => ({
  useReview: () => ({
    comments: [],
    generateReviewMarkdown: () => '',
    clearComments: vi.fn(),
  }),
}));
vi.mock('@/contexts/ClickedElementsProvider', () => ({
  useClickedElements: () => ({
    generateMarkdown: () => '',
    clearElements: vi.fn(),
  }),
}));
vi.mock('@/contexts/EntriesContext', () => ({
  useEntries: () => ({ entries: [] }),
}));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'project-1' }),
}));
vi.mock('@/contexts/RetryUiContext', () => ({
  useRetryUi: () => ({ activeRetryProcessId: null }),
}));
vi.mock('@/utils/executor', () => ({
  getLatestProfileFromProcesses: () => ({
    executor: 'CLAUDE_CODE',
    variant: null,
  }),
}));
vi.mock('@/hooks/useScratch', () => ({
  useScratch: () => ({
    scratch: state.draft
      ? {
          payload: {
            type: 'DRAFT_FOLLOW_UP',
            data: { message: state.draft, executor_profile_id: null },
          },
        }
      : undefined,
    updateScratch: vi.fn().mockResolvedValue(undefined),
    isLoading: false,
  }),
}));
vi.mock('@/hooks/useFollowUpSend', () => ({
  useFollowUpSend: () => ({
    isSendingFollowUp: false,
    followUpError: state.followUpError,
    setFollowUpError: vi.fn(),
    onSendFollowUp: state.onSendFollowUp,
  }),
}));
vi.mock('@/hooks/useScheduledFollowUp', () => ({
  SCHEDULED_FOLLOW_UP_KEY: 'scheduled-follow-up',
  useScheduledFollowUp: () => ({
    scheduled: state.scheduled,
    isScheduleLoading: false,
    schedule: vi.fn(),
    cancel: vi.fn(),
    cancelInBackground: vi.fn(),
    refresh: vi.fn(),
  }),
}));
vi.mock('@/lib/api', () => ({
  queueApi: {
    getStatus: () => Promise.resolve(state.queue),
    queue: vi.fn(),
    cancel: () => {
      state.cancelQueue();
      return Promise.resolve({ status: 'empty' });
    },
  },
  imagesApi: { uploadForAttempt: vi.fn() },
}));

vi.mock('@/components/ui/wysiwyg', () => ({
  default: (props: {
    value: string;
    placeholder: string;
    disabled?: boolean;
    className?: string;
    onChange?: (value: string) => void;
  }) => (
    <textarea
      aria-label="Message"
      value={props.value}
      placeholder={props.placeholder}
      disabled={props.disabled}
      className={props.className}
      onChange={(e) => props.onChange?.(e.target.value)}
    />
  ),
}));
vi.mock('@/components/tasks/VariantSelector', () => ({
  VariantSelector: () => <button>Model</button>,
}));
vi.mock('@/components/tasks/ScheduleSendButton', () => ({
  ScheduleSendButton: ({ disabled }: { disabled?: boolean }) => (
    <button disabled={disabled}>Send later</button>
  ),
}));
vi.mock('@/components/tasks/ScheduledSendStatus', () => ({
  ScheduledSendStatus: () => <div data-testid="scheduled-status" />,
}));
vi.mock('@/components/tasks/follow-up/FollowUpConflictSection', () => ({
  FollowUpConflictSection: () => null,
}));
vi.mock('@/components/tasks/ClickedElementsBanner', () => ({
  ClickedElementsBanner: () => null,
}));
vi.mock('@/components/tasks/follow-up/BackgroundProcessesNotice', () => ({
  BackgroundProcessesNotice: () => null,
}));

import { TaskFollowUpSection } from './TaskFollowUpSection';

const session = { id: 'session-1', workspace_id: 'attempt-1' } as Session;

let media: FakeMatchMedia;

const setup = async ({ phone }: { phone: boolean }) => {
  if (phone) media.set(PHONE_QUERY, true);
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, retryDelay: 0 } },
  });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  render(<TaskFollowUpSection task={makeTask()} session={session} />, {
    wrapper,
  });
  // Let the queue status arrive.
  await waitFor(() => expect(client.isFetching()).toBe(0));
};

const editor = () => screen.getByRole('textbox', { name: 'Message' });
const button = (name: string | RegExp) =>
  screen.queryByRole('button', { name });
const toggle = () => button(/message options/);
const label = (name: string) => screen.getByText(name);
const type = (text: string) =>
  fireEvent.change(editor(), { target: { value: text } });

beforeEach(() => {
  media = installMatchMedia();
  Object.assign(state, {
    isAttemptRunning: false,
    scheduled: null,
    queue: { status: 'empty' },
    draft: '',
    followUpError: null,
  });
  state.onSendFollowUp.mockReset();
  state.stopExecution.mockReset();
  state.cancelQueue.mockReset();
});

afterEach(() => {
  cleanup();
  media.restore();
});

describe('TaskFollowUpSection on a phone', () => {
  it('is one row when idle: editor and send, the rest folded away', async () => {
    await setup({ phone: true });

    expect(editor()).toBeTruthy();
    expect(button('Send')).not.toBeNull();
    expect(button('Model')).toBeNull();
    expect(button('Attach image')).toBeNull();
    expect(button('Send later')).toBeNull();
    expect(toggle()!.getAttribute('aria-expanded')).toBe('false');
  });

  it('uses a placeholder short enough to fit beside the send button', async () => {
    await setup({ phone: true });
    expect(editor().getAttribute('placeholder')).toBe('Message the agent…');
  });

  it('shows send as an icon, keeping its name for screen readers', async () => {
    await setup({ phone: true });
    expect(label('Send').className).toContain('sr-only');
    expect(button('Send')!.className).toContain('w-10');
  });

  it('unfolds model, attach and send-later when the user starts writing', async () => {
    await setup({ phone: true });

    fireEvent.focus(editor());

    expect(button('Model')).not.toBeNull();
    expect(button('Attach image')).not.toBeNull();
    expect(button('Send later')).not.toBeNull();
  });

  it('keeps send-later out of the primary row', async () => {
    await setup({ phone: true });
    fireEvent.focus(editor());

    const tools = screen.getByTestId('follow-up-tools');
    expect(tools.contains(button('Send later'))).toBe(true);
    expect(tools.contains(button('Send'))).toBe(false);
  });

  it('enables send once there is something to send, and sends it', async () => {
    await setup({ phone: true });
    expect((button('Send') as HTMLButtonElement).disabled).toBe(true);

    type('Please also add tests');
    expect((button('Send') as HTMLButtonElement).disabled).toBe(false);

    fireEvent.click(button('Send')!);
    expect(state.onSendFollowUp).toHaveBeenCalledTimes(1);
  });

  it('shows a saved draft without unfolding the tools', async () => {
    state.draft = 'half-written thought';
    await setup({ phone: true });

    expect((editor() as HTMLTextAreaElement).value).toBe(
      'half-written thought'
    );
    expect(button('Model')).toBeNull();
  });

  it('spells out Queue while the agent is running; stop stays an icon', async () => {
    // An unlabelled clock next to a red stop button gave no clue what a tap
    // would do.
    state.isAttemptRunning = true;
    await setup({ phone: true });

    expect(button('Send')).toBeNull();
    expect(label('Queue').className).not.toContain('sr-only');
    expect(label('Stop').className).toContain('sr-only');

    fireEvent.click(button('Stop')!);
    expect(state.stopExecution).toHaveBeenCalledTimes(1);
  });

  it('has nothing to schedule while the agent is running', async () => {
    state.isAttemptRunning = true;
    await setup({ phone: true });
    fireEvent.click(toggle()!);

    expect(button('Model')).not.toBeNull();
    expect(button('Send later')).toBeNull();
  });

  it('puts a labelled cancel inside the queued notice, not beside the editor', async () => {
    state.isAttemptRunning = true;
    state.queue = {
      status: 'queued',
      message: { data: { message: 'queued text' } },
    };
    await setup({ phone: true });

    const notices = screen.getByTestId('follow-up-notices');
    expect(notices.textContent).toContain('Message queued');
    const cancel = button('Cancel Queue')!;
    expect(notices.contains(cancel)).toBe(true);
    expect(cancel.textContent).toBe('Cancel Queue');
    expect(
      screen.getAllByRole('button', { name: 'Cancel Queue' })
    ).toHaveLength(1);
    expect(button('Queue')).toBeNull();
    expect((editor() as HTMLTextAreaElement).value).toBe('queued text');
  });

  it('cancels the queue from the notice', async () => {
    state.isAttemptRunning = true;
    state.queue = {
      status: 'queued',
      message: { data: { message: 'queued text' } },
    };
    await setup({ phone: true });

    fireEvent.click(button('Cancel Queue')!);

    await waitFor(() => expect(state.cancelQueue).toHaveBeenCalledTimes(1));
  });

  it('keeps a scheduled send in view with no way to fold it away', async () => {
    state.scheduled = {
      scheduled_for: '2026-12-23T18:00:00Z',
      last_error: null,
    };
    await setup({ phone: true });

    expect(screen.queryByTestId('scheduled-status')).not.toBeNull();
    expect((toggle() as HTMLButtonElement).disabled).toBe(true);
    // Nothing to send or schedule on top of it.
    expect(button('Send')).toBeNull();
    expect(button('Send later')).toBeNull();
  });

  it('shows a send error above the editor', async () => {
    state.followUpError = 'The agent could not be reached';
    await setup({ phone: true });

    expect(screen.getByTestId('follow-up-notices').textContent).toContain(
      'The agent could not be reached'
    );
  });

  it('leaves the notice area empty when there is nothing to say', async () => {
    await setup({ phone: true });
    expect(screen.getByTestId('follow-up-notices').childNodes).toHaveLength(0);
  });
});

describe('TaskFollowUpSection on a wide screen', () => {
  it('shows every control at once, with text on the buttons', async () => {
    await setup({ phone: false });

    expect(button('Model')).not.toBeNull();
    expect(button('Attach image')).not.toBeNull();
    expect(button('Send later')).not.toBeNull();
    expect(label('Send').className).not.toContain('sr-only');
    expect(toggle()).toBeNull();
  });

  it('keeps the long placeholder with its hints', async () => {
    await setup({ phone: false });
    expect(editor().getAttribute('placeholder')).toContain('Type @');
  });

  it('keeps send-later beside send', async () => {
    await setup({ phone: false });
    const send = button('Send')!;
    expect(send.parentElement!.contains(button('Send later'))).toBe(true);
  });

  it('shows queue and stop with text while the agent is running', async () => {
    state.isAttemptRunning = true;
    await setup({ phone: false });

    expect(label('Queue').className).not.toContain('sr-only');
    expect(label('Stop').className).not.toContain('sr-only');
    expect(button('Send later')).toBeNull();
  });

  it('keeps cancel-queue in the action bar, with no second one in the notice', async () => {
    state.isAttemptRunning = true;
    state.queue = {
      status: 'queued',
      message: { data: { message: 'queued text' } },
    };
    await setup({ phone: false });

    const cancel = screen.getAllByRole('button', { name: 'Cancel Queue' });
    expect(cancel).toHaveLength(1);
    expect(cancel[0].parentElement!.contains(button('Stop'))).toBe(true);
  });

  it('shows a scheduled send in the action bar', async () => {
    state.scheduled = {
      scheduled_for: '2026-12-23T18:00:00Z',
      last_error: null,
    };
    await setup({ phone: false });

    expect(screen.queryByTestId('scheduled-status')).not.toBeNull();
    expect(button('Send')).toBeNull();
  });
});

describe('TaskFollowUpSection when the screen changes', () => {
  it('switches layout without losing what was typed', async () => {
    await setup({ phone: false });
    type('keep me');

    media.set(PHONE_QUERY, true);

    expect((editor() as HTMLTextAreaElement).value).toBe('keep me');
    expect(toggle()).not.toBeNull();
    expect(label('Send').className).toContain('sr-only');
  });
});
