import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ReactNode } from 'react';
import type { Session } from 'shared/types';

import { makeTask } from '@/test/fixtures';
import { makeQueryClient } from '@/test/render';

// What the follow-up box sends, queues and schedules, and when it lets the
// user do so. TaskFollowUpSection.test.tsx covers its layout; this file covers
// its behaviour. The send/schedule hooks, the draft saver, the variant hook
// and the prompt builders all run for real; only the network (the API
// modules), the server-side draft store, the attempt's execution state and
// the heavyweight widgets are stood in for.

const s = vi.hoisted(() => ({
  isAttemptRunning: false,
  isStopping: false,
  processes: [] as unknown[],
  scratchMessage: undefined as string | undefined,
  scratchLoading: false,
  updateScratch: vi.fn(),
  branchStatus: undefined as unknown,
  refetchBranchStatus: vi.fn(),
  refetchAttemptBranch: vi.fn(),
  reviewMarkdown: '',
  comments: [] as unknown[],
  clearComments: vi.fn(),
  clickedMarkdown: '',
  clearClicked: vi.fn(),
  entries: [] as unknown[],
  activeRetryProcessId: null as string | null,
  stopExecution: vi.fn(),
  enableScope: vi.fn(),
  disableScope: vi.fn(),
  shortcut: null as null | {
    handler: (e?: KeyboardEvent) => void;
    when: boolean;
  },
  conflictSection: vi.fn(),
  editor: null as null | {
    onCmdEnter?: () => void;
    onPasteFiles?: (f: File[]) => Promise<void>;
  },
  api: {
    followUp: vi.fn(),
    queueStatus: vi.fn(),
    queue: vi.fn(),
    cancelQueue: vi.fn(),
    getSchedule: vi.fn(),
    schedule: vi.fn(),
    cancelSchedule: vi.fn(),
    upload: vi.fn(),
  },
}));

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
  useHotkeysContext: () => ({
    enableScope: s.enableScope,
    disableScope: s.disableScope,
  }),
}));
vi.mock('@/keyboard', () => ({
  useKeySubmitFollowUp: (
    handler: (e?: KeyboardEvent) => void,
    opts: { when: boolean }
  ) => {
    s.shortcut = { handler, when: opts.when };
  },
  Scope: { FOLLOW_UP: 'follow-up', FOLLOW_UP_READY: 'follow-up-ready' },
}));
vi.mock('@/hooks', () => ({
  useBranchStatus: () => ({
    data: s.branchStatus,
    refetch: s.refetchBranchStatus,
  }),
}));
vi.mock('@/hooks/useAttemptRepo', () => ({
  useAttemptRepo: () => ({ repos: [{ id: 'repo-1' }] }),
}));
vi.mock('@/hooks/useAttemptExecution', () => ({
  useAttemptExecution: () => ({
    isAttemptRunning: s.isAttemptRunning,
    stopExecution: s.stopExecution,
    isStopping: s.isStopping,
    processes: s.processes,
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
  useAttemptBranch: () => ({
    branch: 'vk/1234-fix',
    refetch: s.refetchAttemptBranch,
  }),
}));
vi.mock('@/hooks/useIsPhone', () => ({ useIsPhone: () => false }));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ profiles: { CLAUDE_CODE: { DEFAULT: {} } } }),
}));
vi.mock('@/contexts/ReviewProvider', () => ({
  useReview: () => ({
    comments: s.comments,
    generateReviewMarkdown: () => s.reviewMarkdown,
    clearComments: s.clearComments,
  }),
}));
vi.mock('@/contexts/ClickedElementsProvider', () => ({
  useClickedElements: () => ({
    generateMarkdown: () => s.clickedMarkdown,
    clearElements: s.clearClicked,
  }),
}));
vi.mock('@/contexts/EntriesContext', () => ({
  useEntries: () => ({ entries: s.entries }),
}));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'project-1' }),
}));
vi.mock('@/contexts/RetryUiContext', () => ({
  useRetryUi: () => ({ activeRetryProcessId: s.activeRetryProcessId }),
}));
vi.mock('@/hooks/useScratch', () => ({
  useScratch: () => ({
    scratch:
      s.scratchMessage === undefined
        ? undefined
        : {
            payload: {
              type: 'DRAFT_FOLLOW_UP',
              data: { message: s.scratchMessage, executor_profile_id: null },
            },
          },
    updateScratch: s.updateScratch,
    isLoading: s.scratchLoading,
  }),
}));
vi.mock('@/lib/api', () => ({
  sessionsApi: { followUp: s.api.followUp },
  queueApi: {
    getStatus: s.api.queueStatus,
    queue: s.api.queue,
    cancel: s.api.cancelQueue,
  },
  scheduleApi: {
    get: s.api.getSchedule,
    schedule: s.api.schedule,
    cancel: s.api.cancelSchedule,
  },
  imagesApi: { uploadForAttempt: s.api.upload },
}));

vi.mock('@/components/ui/wysiwyg', () => ({
  default: (props: {
    value: string;
    placeholder: string;
    disabled?: boolean;
    onChange?: (value: string) => void;
    onCmdEnter?: () => void;
    onPasteFiles?: (f: File[]) => Promise<void>;
  }) => {
    s.editor = props;
    return (
      <textarea
        aria-label="Message"
        value={props.value}
        placeholder={props.placeholder}
        disabled={props.disabled}
        onChange={(e) => props.onChange?.(e.target.value)}
      />
    );
  },
}));
vi.mock('@/components/tasks/VariantSelector', () => ({
  VariantSelector: (props: {
    selectedVariant: string | null;
    onChange: (v: string | null) => void;
    disabled?: boolean;
  }) => (
    <button disabled={props.disabled} onClick={() => props.onChange('PLAN')}>
      Model {String(props.selectedVariant)}
    </button>
  ),
}));
const SCHEDULE_AT = new Date('2026-12-28T18:00:00Z');
vi.mock('@/components/tasks/ScheduleSendButton', () => ({
  ScheduleSendButton: (props: {
    disabled?: boolean;
    onSchedule: (d: Date) => void;
  }) => (
    <button
      disabled={props.disabled}
      onClick={() => props.onSchedule(new Date('2026-12-28T18:00:00Z'))}
    >
      Send later
    </button>
  ),
}));
vi.mock('@/components/tasks/ScheduledSendStatus', () => ({
  ScheduledSendStatus: (props: { onCancel: () => void }) => (
    <button onClick={props.onCancel}>Cancel scheduled send</button>
  ),
}));
vi.mock('@/components/tasks/follow-up/FollowUpConflictSection', () => ({
  FollowUpConflictSection: (props: unknown) => {
    s.conflictSection(props);
    return null;
  },
}));
vi.mock('@/components/tasks/ClickedElementsBanner', () => ({
  ClickedElementsBanner: () => null,
}));

import { TaskFollowUpSection } from './TaskFollowUpSection';

const session = { id: 'session-1', workspace_id: 'attempt-1' } as Session;

const agentProcess = (id: string, variant: string | null) => ({
  id,
  executor_action: {
    typ: {
      type: 'CodingAgentFollowUpRequest',
      prompt: 'p',
      executor_profile_id: { executor: 'CLAUDE_CODE', variant },
    },
    next_action: null,
  },
});

const queued = (message: string) => ({
  status: 'queued',
  message: { session_id: 'session-1', data: { message } },
});

let client = makeQueryClient();

const ui = (props: { session?: Session } = { session }) => (
  <TaskFollowUpSection task={makeTask()} {...props} />
);
const Wrapper = ({ children }: { children: ReactNode }) => (
  <QueryClientProvider client={client}>{children}</QueryClientProvider>
);

const setup = async (props?: { session?: Session }) => {
  const result = render(ui(props), { wrapper: Wrapper });
  await waitFor(() => expect(client.isFetching()).toBe(0));
  return result;
};

const editor = () =>
  screen.getByRole('textbox', { name: 'Message' }) as HTMLTextAreaElement;
const button = (name: string | RegExp) =>
  screen.getByRole('button', { name }) as HTMLButtonElement;
const queryButton = (name: string | RegExp) =>
  screen.queryByRole('button', { name });
const type = (text: string) =>
  fireEvent.change(editor(), { target: { value: text } });

beforeEach(() => {
  client = makeQueryClient();
  Object.assign(s, {
    isAttemptRunning: false,
    isStopping: false,
    processes: [agentProcess('p1', 'OPUS')],
    scratchMessage: undefined,
    scratchLoading: false,
    branchStatus: undefined,
    reviewMarkdown: '',
    comments: [],
    clickedMarkdown: '',
    entries: [],
    activeRetryProcessId: null,
    shortcut: null,
    editor: null,
  });
  s.updateScratch.mockResolvedValue(undefined);
  s.api.followUp.mockResolvedValue(undefined);
  s.api.queueStatus.mockResolvedValue({ status: 'empty' });
  s.api.queue.mockImplementation((_id, body) =>
    Promise.resolve(queued(body.message))
  );
  s.api.cancelQueue.mockResolvedValue({ status: 'empty' });
  s.api.getSchedule.mockResolvedValue(null);
  s.api.schedule.mockImplementation((_id, body) =>
    Promise.resolve({ session_id: 'session-1', last_error: null, ...body })
  );
  s.api.cancelSchedule.mockResolvedValue(null);
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const conflicted = () => [
  {
    repo_id: 'repo-1',
    repo_name: 'app',
    target_branch_name: 'main',
    is_rebase_in_progress: true,
    conflicted_files: ['src/a.ts'],
    conflict_op: 'rebase',
  },
];

describe('rendering states', () => {
  it('renders nothing without a session', async () => {
    const { container } = await setup({ session: undefined });
    expect(container.innerHTML).toBe('');
  });

  it('shows a spinner while the draft is loading', async () => {
    s.scratchLoading = true;
    const { container } = await setup();
    expect(container.querySelector('.animate-spin')).not.toBeNull();
    expect(screen.queryByRole('textbox')).toBeNull();
  });

  it('starts from the saved draft and the last run variant', async () => {
    s.scratchMessage = 'draft text';
    await setup();
    expect(editor().value).toBe('draft text');
    expect(button('Model OPUS')).toBeTruthy();
  });
});

describe('sending', () => {
  it('sends the typed message with the last executor and variant', async () => {
    await setup();
    expect(button('Send').disabled).toBe(true);
    type('add tests');
    expect(button('Send').disabled).toBe(false);

    await act(async () => {
      fireEvent.click(button('Send'));
    });
    expect(s.api.followUp).toHaveBeenCalledWith('session-1', {
      prompt: 'add tests',
      executor_profile_id: { executor: 'CLAUDE_CODE', variant: 'OPUS' },
      retry_process_id: null,
      force_when_dirty: null,
      perform_git_reset: null,
    });
    expect(editor().value).toBe('');
  });

  it('saves the draft before sending, so a late save cannot resurrect it', async () => {
    await setup();
    type('add tests');
    await act(async () => {
      fireEvent.click(button('Send'));
    });
    expect(s.updateScratch).toHaveBeenCalledWith({
      payload: {
        type: 'DRAFT_FOLLOW_UP',
        data: {
          message: 'add tests',
          executor_profile_id: { executor: 'CLAUDE_CODE', variant: 'OPUS' },
        },
      },
    });
    expect(s.updateScratch.mock.invocationCallOrder[0]).toBeLessThan(
      s.api.followUp.mock.invocationCallOrder[0]
    );
  });

  it('sends with the variant the user picked', async () => {
    await setup();
    type('go');
    fireEvent.click(button('Model OPUS'));
    await act(async () => {
      fireEvent.click(button('Send'));
    });
    expect(s.api.followUp.mock.calls[0][1].executor_profile_id.variant).toBe(
      'PLAN'
    );
  });

  it('saves a variant change to the draft straight away', async () => {
    await setup();
    type('half');
    fireEvent.click(button('Model OPUS'));
    await waitFor(() =>
      expect(s.updateScratch).toHaveBeenCalledWith({
        payload: {
          type: 'DRAFT_FOLLOW_UP',
          data: {
            message: 'half',
            executor_profile_id: { executor: 'CLAUDE_CODE', variant: 'PLAN' },
          },
        },
      })
    );
  });

  it('saves typing to the draft after a pause', async () => {
    await setup();
    type('typed');
    expect(s.updateScratch).not.toHaveBeenCalled();
    await waitFor(
      () =>
        expect(s.updateScratch.mock.lastCall?.[0].payload.data.message).toBe(
          'typed'
        ),
      { timeout: 1500 }
    );
  });

  it('shows a send failure, keeps the text, and clears the error on edit', async () => {
    s.api.followUp.mockRejectedValue(new Error('agent offline'));
    await setup();
    type('try this');
    await act(async () => {
      fireEvent.click(button('Send'));
    });
    expect(
      screen.getByText('Failed to start follow-up execution: agent offline')
    ).toBeTruthy();
    expect(editor().value).toBe('try this');

    type('try this again');
    expect(screen.queryByText(/Failed to start/)).toBeNull();
  });

  it('cannot send before the attempt has any process', async () => {
    s.processes = [];
    await setup();
    type('hello');
    expect(button('Send').disabled).toBe(true);
  });

  it('sends review comments on their own, then clears them', async () => {
    s.reviewMarkdown = '## Review\n- rename foo';
    s.comments = [{ id: 'c1' }];
    await setup();
    expect(screen.getByText(/rename foo/)).toBeTruthy();
    expect(editor().placeholder).toContain('(Optional)');
    expect(button('Send').disabled).toBe(false);

    await act(async () => {
      fireEvent.click(button('Send'));
    });
    expect(s.api.followUp.mock.calls[0][1].prompt).toBe(
      '## Review\n- rename foo'
    );
    expect(s.clearComments).toHaveBeenCalled();
    expect(s.clearClicked).toHaveBeenCalled();
  });

  it('offers to clear review comments', async () => {
    s.comments = [{ id: 'c1' }];
    s.reviewMarkdown = 'r';
    await setup();
    fireEvent.click(button('Clear Review Comments'));
    expect(s.clearComments).toHaveBeenCalledTimes(1);
  });

  it('becomes Resolve conflicts and prepends the instructions when a rebase conflicted', async () => {
    s.branchStatus = conflicted();
    await setup();
    const resolve = button('Resolve conflicts');
    expect(resolve.disabled).toBe(false);

    const props = s.conflictSection.mock.lastCall![0];
    expect(props.conflictResolutionInstructions).toContain('src/a.ts');
    expect(props.enableResolve).toBe(true);
    expect(props.enableAbort).toBe(true);

    type('be careful');
    await act(async () => {
      fireEvent.click(button('Resolve conflicts'));
    });
    const prompt: string = s.api.followUp.mock.calls[0][1].prompt;
    expect(prompt.startsWith(props.conflictResolutionInstructions)).toBe(true);
    expect(prompt.endsWith('\n\nbe careful')).toBe(true);
  });
});

describe('when typing is blocked', () => {
  it('locks the editor while a tool call awaits approval', async () => {
    s.entries = [
      {
        type: 'NORMALIZED_ENTRY',
        content: {
          entry_type: {
            type: 'tool_use',
            status: { status: 'pending_approval' },
          },
        },
      },
    ];
    s.scratchMessage = 'draft';
    await setup();
    expect(editor().disabled).toBe(true);
    expect(button('Send').disabled).toBe(true);
    expect(button('Attach image').disabled).toBe(true);
    expect(s.shortcut!.when).toBe(false);
  });

  it('does not offer to abort a conflicted rebase during an approval', async () => {
    s.entries = [
      {
        type: 'NORMALIZED_ENTRY',
        content: {
          entry_type: {
            type: 'tool_use',
            status: { status: 'pending_approval' },
          },
        },
      },
    ];
    s.branchStatus = conflicted();
    await setup();
    const props = s.conflictSection.mock.lastCall![0];
    expect(props.isEditable).toBe(false);
    expect(props.enableResolve).toBe(false);
    expect(props.enableAbort).toBe(false);
  });

  it('ignores entries that are not pending approvals', async () => {
    s.entries = [
      { type: 'STDOUT', content: 'x' },
      {
        type: 'NORMALIZED_ENTRY',
        content: {
          entry_type: { type: 'tool_use', status: { status: 'success' } },
        },
      },
    ];
    await setup();
    expect(editor().disabled).toBe(false);
  });

  it('locks and dims the box while a retry is being edited', async () => {
    s.activeRetryProcessId = 'p1';
    const { container } = await setup();
    expect(editor().disabled).toBe(true);
    expect(container.querySelector('.opacity-50')).not.toBeNull();
  });
});

describe('while the agent is running', () => {
  beforeEach(() => {
    s.isAttemptRunning = true;
  });

  it('stops the run', async () => {
    await setup();
    fireEvent.click(button('Stop'));
    expect(s.stopExecution).toHaveBeenCalled();
  });

  it('disables Stop while stopping', async () => {
    s.isStopping = true;
    await setup();
    expect(screen.queryByText('Stop')).toBeNull();
    const stop = screen
      .getAllByRole('button')
      .find((b) => b.className.includes('destructive')) as HTMLButtonElement;
    expect(stop.disabled).toBe(true);
  });

  it('queues the message, leaving conflict instructions out', async () => {
    s.branchStatus = conflicted();
    await setup();
    expect(button('Queue').disabled).toBe(true);
    type('next: docs');
    await act(async () => {
      fireEvent.click(button('Queue'));
    });
    expect(s.api.queue).toHaveBeenCalledWith('session-1', {
      message: 'next: docs',
      executor_profile_id: { executor: 'CLAUDE_CODE', variant: 'OPUS' },
    });
    // Saved first, so the draft is not recreated after the queue consumes it.
    expect(s.updateScratch.mock.invocationCallOrder[0]).toBeLessThan(
      s.api.queue.mock.invocationCallOrder[0]
    );
    expect(await screen.findByText(/Message queued/)).toBeTruthy();
    expect(queryButton('Queue')).toBeNull();
  });

  it('shows and cancels a queued message', async () => {
    s.api.queueStatus.mockResolvedValue(queued('queued text'));
    await setup();
    expect(editor().value).toBe('queued text');
    await act(async () => {
      fireEvent.click(button('Cancel Queue'));
    });
    expect(s.api.cancelQueue).toHaveBeenCalledWith('session-1');
    await waitFor(() => expect(queryButton('Queue')).not.toBeNull());
  });

  it('cancels the queue when the user edits the queued message', async () => {
    s.api.queueStatus.mockResolvedValue(queued('queued text'));
    await setup();
    await act(async () => {
      type('queued text, amended');
    });
    expect(s.api.cancelQueue).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(queryButton('Queue')).not.toBeNull());
    expect(editor().value).toBe('queued text, amended');
  });

  it('queues on Cmd+Enter instead of sending', async () => {
    await setup();
    type('later');
    await act(async () => {
      s.editor!.onCmdEnter!();
    });
    expect(s.api.queue).toHaveBeenCalled();
    expect(s.api.followUp).not.toHaveBeenCalled();
  });

  it('does not queue twice on Cmd+Enter', async () => {
    s.api.queueStatus.mockResolvedValue(queued('already'));
    await setup();
    await act(async () => {
      s.shortcut!.handler();
    });
    expect(s.api.queue).not.toHaveBeenCalled();
  });

  it('refreshes branch status once the run finishes', async () => {
    const { rerender } = await setup();
    expect(s.refetchBranchStatus).not.toHaveBeenCalled();
    s.isAttemptRunning = false;
    rerender(ui());
    expect(s.refetchBranchStatus).toHaveBeenCalledTimes(1);
    expect(s.refetchAttemptBranch).toHaveBeenCalledTimes(1);
  });

  it('re-reads the queue and draft when a new process starts', async () => {
    s.api.queueStatus.mockResolvedValue(queued('q'));
    const { rerender } = await setup();
    // The queued message was consumed by the new run.
    s.api.queueStatus.mockResolvedValue({ status: 'empty' });
    s.processes = [...s.processes, agentProcess('p2', 'OPUS')];
    rerender(ui());
    await waitFor(() => expect(queryButton('Queue')).not.toBeNull());
    expect(editor().value).toBe('');
  });
});

describe('keyboard submit', () => {
  it('sends on Cmd+Enter when idle', async () => {
    await setup();
    type('now');
    expect(s.shortcut!.when).toBe(true);
    await act(async () => {
      s.editor!.onCmdEnter!();
    });
    expect(s.api.followUp).toHaveBeenCalled();
  });

  it('is not armed with nothing to send', async () => {
    await setup();
    expect(s.shortcut!.when).toBe(false);
  });

  it('enables the follow-up scopes while the editor has focus', async () => {
    await setup();
    s.enableScope.mockClear();
    fireEvent.focus(editor());
    expect(s.enableScope).toHaveBeenCalledWith('follow-up');
    expect(s.enableScope).toHaveBeenCalledWith('follow-up-ready');

    fireEvent.blur(editor());
    expect(s.disableScope).toHaveBeenCalledWith('follow-up');
  });
});

describe('scheduling', () => {
  it('schedules the full prompt, conflict instructions included', async () => {
    s.branchStatus = conflicted();
    await setup();
    type('then deploy');
    await act(async () => {
      fireEvent.click(button('Send later'));
    });
    const [id, body] = s.api.schedule.mock.calls[0];
    expect(id).toBe('session-1');
    expect(body.prompt).toContain('src/a.ts');
    expect(body.prompt.endsWith('\n\nthen deploy')).toBe(true);
    expect(body.executor_profile_id).toEqual({
      executor: 'CLAUDE_CODE',
      variant: 'OPUS',
    });
    expect(body.scheduled_for).toBe(SCHEDULE_AT.toISOString());
    // Scheduled: no send button, status shown instead.
    expect(
      await screen.findByRole('button', { name: 'Cancel scheduled send' })
    ).toBeTruthy();
    expect(queryButton('Resolve conflicts')).toBeNull();

    await act(async () => {
      fireEvent.click(button('Cancel scheduled send'));
    });
    expect(s.api.cancelSchedule).toHaveBeenCalledWith('session-1');
    await waitFor(() =>
      expect(queryButton('Resolve conflicts')).not.toBeNull()
    );
  });

  it('does nothing on Cmd+Enter while a send is scheduled', async () => {
    s.api.getSchedule.mockResolvedValue({
      session_id: 'session-1',
      prompt: 'p',
      executor_profile_id: { executor: 'CLAUDE_CODE', variant: null },
      scheduled_for: SCHEDULE_AT.toISOString(),
      last_error: null,
    });
    s.scratchMessage = 'p';
    await setup();
    await act(async () => {
      s.shortcut!.handler();
    });
    expect(s.api.followUp).not.toHaveBeenCalled();
  });

  it('cancels the scheduled send when the message is edited', async () => {
    s.api.getSchedule.mockResolvedValue({
      session_id: 'session-1',
      prompt: 'p',
      executor_profile_id: { executor: 'CLAUDE_CODE', variant: null },
      scheduled_for: SCHEDULE_AT.toISOString(),
      last_error: null,
    });
    await setup();
    await act(async () => {
      type('changed my mind');
    });
    expect(s.api.cancelSchedule).toHaveBeenCalledWith('session-1');
    await waitFor(() => expect(queryButton('Send')).not.toBeNull());
  });

  it('does not cancel anything when editing with no schedule', async () => {
    await setup();
    type('x');
    expect(s.api.cancelSchedule).not.toHaveBeenCalled();
    expect(s.api.cancelQueue).not.toHaveBeenCalled();
  });
});

describe('images', () => {
  const png = (name: string) => new File(['x'], name, { type: 'image/png' });

  it('appends a pasted image to the message as markdown', async () => {
    s.api.upload.mockResolvedValue({
      original_name: 'shot.png',
      file_path: '.vibe-images/shot.png',
    });
    await setup();
    type('look');
    await act(async () => {
      await s.editor!.onPasteFiles!([png('shot.png')]);
    });
    expect(s.api.upload).toHaveBeenCalledWith('attempt-1', expect.any(File));
    expect(editor().value).toBe('look\n\n![shot.png](.vibe-images/shot.png)');
  });

  it('cancels a queued message and builds on it when an image is pasted', async () => {
    s.isAttemptRunning = true;
    s.api.queueStatus.mockResolvedValue(queued('queued text'));
    s.api.upload.mockResolvedValue({
      original_name: 'a.png',
      file_path: 'p/a.png',
    });
    await setup();
    await act(async () => {
      await s.editor!.onPasteFiles!([png('a.png')]);
    });
    expect(s.api.cancelQueue).toHaveBeenCalled();
    await waitFor(() =>
      expect(editor().value).toBe('queued text\n\n![a.png](p/a.png)')
    );
  });

  it('logs and skips an image that fails to upload', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {});
    s.api.upload
      .mockRejectedValueOnce(new Error('too big'))
      .mockResolvedValueOnce({ original_name: 'b.png', file_path: 'p/b.png' });
    await setup();
    await act(async () => {
      await s.editor!.onPasteFiles!([png('a.png'), png('b.png')]);
    });
    expect(editor().value).toBe('![b.png](p/b.png)');
    expect(err).toHaveBeenCalledWith(
      'Failed to upload image:',
      expect.any(Error)
    );
    err.mockRestore();
  });

  it('uploads only the images picked with the attach button', async () => {
    s.api.upload.mockResolvedValue({
      original_name: 'i.png',
      file_path: 'p/i.png',
    });
    const { container } = await setup();
    const input = container.querySelector(
      'input[type="file"]'
    ) as HTMLInputElement;
    const click = vi.spyOn(input, 'click');
    fireEvent.click(button('Attach image'));
    expect(click).toHaveBeenCalled();

    await act(async () => {
      fireEvent.change(input, {
        target: {
          files: [
            png('i.png'),
            new File(['t'], 't.txt', { type: 'text/plain' }),
          ],
        },
      });
    });
    expect(s.api.upload).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(editor().value).toBe('![i.png](p/i.png)'));
  });
});
