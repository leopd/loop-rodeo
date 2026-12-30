import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type {
  ActionType,
  NormalizedEntry,
  NormalizedEntryType,
  ToolStatus,
} from 'shared/types';
import type { WorkspaceWithSession } from '@/types/attempt';
import type { ProcessStartPayload } from '@/types/logs';

import DisplayConversationEntry from './DisplayConversationEntry';

// The entry renderer is one big switch over entry types. These tests drive the
// real switch and the real cards it builds (tool, script, plan, collapsible
// system/error), and stand in only for the leaf components that have their own
// tests or need a backend: the editor, the file-diff renderer, the approval
// wrapper, the next-action card and the prompt bubble.

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts?.toolName ? `${key}:${opts.toolName}` : key,
  }),
}));

vi.mock('@/components/ui/wysiwyg', () => ({
  default: ({ value }: { value: string }) => (
    <div data-testid="markdown">{value}</div>
  ),
}));

const stubs = vi.hoisted(() => ({
  fileChange: vi.fn(),
  nextAction: vi.fn(),
  userMessage: vi.fn(),
  pendingApproval: vi.fn(),
  scriptFixerShow: vi.fn(),
  repos: [] as Array<{ id: string }>,
  greyed: new Set<string>(),
}));

vi.mock('./FileChangeRenderer', () => ({
  default: (props: { path: string; change: { action: string } }) => {
    stubs.fileChange(props);
    return (
      <div data-testid="file-change">
        {props.path}:{props.change.action}
      </div>
    );
  },
}));

vi.mock('./NextActionCard', () => ({
  NextActionCard: (props: unknown) => {
    stubs.nextAction(props);
    return <div data-testid="next-action" />;
  },
}));

vi.mock('./UserMessage', () => ({
  default: (props: { content: string }) => {
    stubs.userMessage(props);
    return <div data-testid="user-message">{props.content}</div>;
  },
}));

vi.mock('./PendingApprovalEntry', () => ({
  default: (props: { children: React.ReactNode }) => {
    stubs.pendingApproval(props);
    return <div data-testid="pending-approval">{props.children}</div>;
  },
}));

vi.mock('./TurnTiming', () => ({
  RunningFor: ({ processId }: { processId: string }) => (
    <span data-testid="running-for">{processId}</span>
  ),
}));

vi.mock('@/contexts/RetryUiContext', () => ({
  useRetryUi: () => ({
    isProcessGreyed: (id?: string) => !!id && stubs.greyed.has(id),
  }),
}));

vi.mock('@/hooks/useAttemptRepo', () => ({
  useAttemptRepo: () => ({ repos: stubs.repos }),
}));

vi.mock('@/components/dialogs/scripts/ScriptFixerDialog', () => ({
  ScriptFixerDialog: { show: stubs.scriptFixerShow },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  stubs.repos = [];
  stubs.greyed.clear();
});

// Expansion state lives in a module-level store keyed by expansionKey, so each
// render gets a fresh key or one test's toggle leaks into the next.
let keySeq = 0;
const freshKey = () => `dce-${++keySeq}`;

const entry = (
  entry_type: NormalizedEntryType,
  content = ''
): NormalizedEntry => ({ timestamp: null, entry_type, content });

const toolUse = (
  action_type: ActionType,
  {
    tool_name = 'SomeTool',
    status = { status: 'success' } as ToolStatus,
    content = '',
  }: { tool_name?: string; status?: ToolStatus; content?: string } = {}
) => entry({ type: 'tool_use', tool_name, action_type, status }, content);

const workspace = (
  overrides: Partial<WorkspaceWithSession> = {}
): WorkspaceWithSession => ({
  id: 'ws-1',
  task_id: 'task-1',
  container_ref: '/tmp/wt',
  branch: 'lr/branch',
  agent_working_dir: null,
  setup_completed_at: null,
  created_at: '2026-01-01T00:00:00Z',
  updated_at: '2026-01-01T00:00:00Z',
  archived: false,
  pinned: false,
  name: null,
  session: {
    id: 'sess-1',
    workspace_id: 'ws-1',
    executor: 'CLAUDE_CODE',
    looptag_name: null,
    looptag_attachment_id: null,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
  },
  ...overrides,
});

const renderEntry = (
  e: NormalizedEntry | ProcessStartPayload,
  props: Partial<Parameters<typeof DisplayConversationEntry>[0]> = {}
) =>
  render(
    <DisplayConversationEntry entry={e} expansionKey={freshKey()} {...props} />
  );

const pendingStatus: ToolStatus = {
  status: 'pending_approval',
  approval_id: 'appr-1',
  requested_at: '2026-01-01T00:00:00Z',
  timeout_at: '2026-01-01T01:00:00Z',
};

describe('message entries', () => {
  it('renders token usage entries as nothing', () => {
    const { container } = renderEntry(
      entry({
        type: 'token_usage_info',
        total_tokens: 10,
        model_context_window: 100,
      } as NormalizedEntryType)
    );
    expect(container.innerHTML).toBe('');
  });

  it('hands user messages to UserMessage with the turn key', () => {
    const ws = workspace();
    render(
      <DisplayConversationEntry
        entry={entry({ type: 'user_message' }, 'please fix it')}
        expansionKey="turn-7"
        executionProcessId="proc-1"
        taskAttempt={ws}
      />
    );
    expect(screen.getByTestId('user-message').textContent).toBe(
      'please fix it'
    );
    expect(stubs.userMessage).toHaveBeenCalledWith(
      expect.objectContaining({
        executionProcessId: 'proc-1',
        taskAttempt: ws,
        turnKey: 'turn-7',
      })
    );
  });

  it('shows user feedback with the denied tool name', () => {
    renderEntry(
      entry({ type: 'user_feedback', denied_tool: 'Bash' }, 'not like that')
    );
    expect(screen.getByText('conversation.deniedByUser:Bash')).toBeTruthy();
    expect(screen.getByTestId('markdown').textContent).toBe('not like that');
  });

  it('renders assistant messages and thinking as markdown', () => {
    renderEntry(entry({ type: 'assistant_message' }, '**done**'));
    expect(screen.getByTestId('markdown').textContent).toBe('**done**');
    cleanup();

    const { container } = renderEntry(entry({ type: 'thinking' }, 'hmm'));
    expect(screen.getByTestId('markdown').textContent).toBe('hmm');
    expect(container.querySelector('.opacity-60')).not.toBeNull();
  });

  it('shows a loading placeholder with a running timer for the process', () => {
    const { container } = renderEntry(entry({ type: 'loading' }), {
      executionProcessId: 'proc-9',
    });
    expect(container.querySelector('.animate-pulse')).not.toBeNull();
    expect(screen.getByTestId('running-for').textContent).toBe('proc-9');
  });

  it('omits the running timer when there is no process', () => {
    renderEntry(entry({ type: 'loading' }));
    expect(screen.queryByTestId('running-for')).toBeNull();
  });

  it('passes next-action details and attempt identity to NextActionCard', () => {
    const task = { id: 't1' } as never;
    renderEntry(
      entry({
        type: 'next_action',
        failed: true,
        execution_processes: 2,
        needs_setup: true,
      }),
      { taskAttempt: workspace(), task }
    );
    expect(stubs.nextAction).toHaveBeenCalledWith({
      attemptId: 'ws-1',
      sessionId: 'sess-1',
      containerRef: '/tmp/wt',
      failed: true,
      execution_processes: 2,
      task,
      needsSetup: true,
    });
  });
});

describe('system and error messages', () => {
  it('shows a single-line system message in full with no toggle', () => {
    const { container } = renderEntry(
      entry({ type: 'system_message' }, 'Model: opus')
    );
    expect(screen.getByTestId('markdown').textContent).toBe('Model: opus');
    expect(container.querySelector('svg.lucide-chevron-down')).toBeNull();
  });

  it('collapses a multi-line system message to its first line until clicked', () => {
    const { container } = renderEntry(
      entry({ type: 'system_message' }, 'line one\nline two')
    );
    expect(screen.getByTestId('markdown').textContent).toBe('line one');

    fireEvent.click(container.querySelector('.cursor-pointer')!);
    expect(screen.getByTestId('markdown').textContent).toBe(
      'line one\nline two'
    );
  });

  it('renders error messages as plain monospace text, collapsed to one line', () => {
    const { container } = renderEntry(
      entry(
        { type: 'error_message', error_type: { type: 'other' } },
        'boom\nstack trace'
      )
    );
    // Errors are not markdown: no editor, raw text.
    expect(screen.queryByTestId('markdown')).toBeNull();
    const body = container.querySelector('.text-destructive')!;
    expect(body.textContent).toBe('boom');
    expect(container.querySelector('.border-red-400\\/40')).not.toBeNull();

    fireEvent.click(container.querySelector('.cursor-pointer')!);
    expect(container.querySelector('.text-destructive')!.textContent).toBe(
      'boom\nstack trace'
    );
  });

  it('greys out entries whose process is being retried', () => {
    stubs.greyed.add('proc-1');
    const { container } = renderEntry(entry({ type: 'system_message' }, 'hi'), {
      executionProcessId: 'proc-1',
    });
    expect(container.querySelector('.opacity-50')).not.toBeNull();
  });
});

describe('command tool calls', () => {
  const command = (
    result: Extract<ActionType, { action: 'command_run' }>['result'],
    opts: { content?: string; tool_name?: string } = {}
  ) =>
    toolUse(
      { action: 'command_run', command: 'npm test', result },
      { content: opts.content ?? 'npm test', tool_name: opts.tool_name }
    );

  it('shows the command inline and reveals args and output on click', () => {
    renderEntry(
      command({
        exit_status: { type: 'exit_code', code: 0 },
        output: 'all green',
      })
    );
    const header = screen.getByRole('button');
    expect(header.textContent).toBe('npm test');
    expect(header.getAttribute('title')).toBe(
      'conversation.toolDetailsToggle.show'
    );
    expect(screen.queryByText('all green')).toBeNull();

    fireEvent.click(header);
    expect(screen.getByText('conversation.args')).toBeTruthy();
    expect(screen.getByText('conversation.output')).toBeTruthy();
    expect(screen.getByText('all green')).toBeTruthy();
    expect(header.getAttribute('title')).toBe(
      'conversation.toolDetailsToggle.hide'
    );

    fireEvent.click(header);
    expect(screen.queryByText('all green')).toBeNull();
  });

  it('labels a multi-line command "Ran" instead of inlining it', () => {
    renderEntry(command(null, { content: 'cd x\nmake' }));
    expect(screen.getByRole('button').textContent).toBe('Ran');
  });

  it.each([
    ['exit code 0', { type: 'exit_code', code: 0 }, 'bg-green-300'],
    ['exit code 1', { type: 'exit_code', code: 1 }, 'bg-red-300'],
    ['success: true', { type: 'success', success: true }, 'bg-green-300'],
    ['success: false', { type: 'success', success: false }, 'bg-red-300'],
  ] as const)('shows a status dot for %s', (_, exit_status, cls) => {
    const { container } = renderEntry(command({ exit_status, output: null }));
    expect(container.querySelector(`.${cls}`)).not.toBeNull();
    expect(container.querySelector('.animate-ping')).toBeNull();
  });

  it('pulses the status dot while the command has no exit status', () => {
    const { container } = renderEntry(command(null));
    expect(container.querySelector('.animate-ping')).not.toBeNull();
  });
});

describe('generic tool calls', () => {
  it('shows JSON args and a JSON result when expanded', () => {
    renderEntry(
      toolUse(
        {
          action: 'tool',
          tool_name: 'mcp__search',
          arguments: { q: 'needle' },
          result: { type: { type: 'json' }, value: { hits: 3 } },
        },
        { tool_name: 'mcp__search' }
      )
    );
    const header = screen.getByRole('button');
    expect(header.textContent).toBe('mcp__search');
    fireEvent.click(header);
    expect(screen.getByText('conversation.result')).toBeTruthy();
    const pres = Array.from(document.querySelectorAll('pre')).map((p) =>
      JSON.parse(p.textContent!)
    );
    expect(pres).toEqual([{ q: 'needle' }, { hits: 3 }]);
  });

  it('renders a markdown result through the editor', () => {
    renderEntry(
      toolUse({
        action: 'tool',
        tool_name: 'docs',
        arguments: null,
        result: { type: { type: 'markdown' }, value: '# Heading' },
      })
    );
    fireEvent.click(screen.getByRole('button'));
    expect(screen.getByTestId('markdown').textContent).toBe('# Heading');
  });

  it('is not expandable when it has neither args nor result', () => {
    renderEntry(
      toolUse({
        action: 'tool',
        tool_name: 'noop',
        arguments: null,
        result: null,
      })
    );
    expect(screen.queryByRole('button')).toBeNull();
  });

  it.each([
    [{ action: 'file_read', path: 'a.ts' }, 'lucide-eye'],
    [{ action: 'search', query: 'x' }, 'lucide-search'],
    [{ action: 'web_fetch', url: 'https://x' }, 'lucide-globe'],
    [
      {
        action: 'task_create',
        description: 'd',
        subagent_type: null,
        result: null,
      },
      'lucide-plus',
    ],
    [
      { action: 'todo_management', todos: [], operation: 'write' },
      'lucide-square-check-big',
    ],
    [{ action: 'other', description: 'x' }, 'lucide-settings'],
  ] as const)('picks the icon for %o', (action_type, iconClass) => {
    const { container } = renderEntry(
      toolUse(action_type as ActionType, { content: 'summary' })
    );
    expect(container.querySelector(`svg.${iconClass}`)).not.toBeNull();
    expect(screen.getByText('summary')).toBeTruthy();
  });

  it('uses the todo icon for a TodoWrite tool whatever its action', () => {
    const { container } = renderEntry(
      toolUse({ action: 'other', description: 'x' }, { tool_name: 'TodoWrite' })
    );
    expect(
      container.querySelector('svg.lucide-square-check-big')
    ).not.toBeNull();
  });

  it('renders a process-start payload as a plain tool card', () => {
    const payload: ProcessStartPayload = {
      processId: 'p1',
      runReason: 'codingagent',
      startedAt: '2026-01-01T00:00:00Z',
      status: 'running',
    };
    const { container } = renderEntry(payload);
    expect(container.textContent).toBe('Tool');
  });

  it('greys out a process-start payload whose process is being retried', () => {
    stubs.greyed.add('p1');
    const { container } = renderEntry(
      {
        processId: 'p1',
        runReason: 'codingagent',
        startedAt: '2026-01-01T00:00:00Z',
        status: 'running',
      },
      { executionProcessId: 'p1' }
    );
    expect(container.querySelector('.pointer-events-none')).not.toBeNull();
  });
});

describe('pending approval', () => {
  it('wraps the tool in PendingApprovalEntry and forces details open', () => {
    renderEntry(
      toolUse(
        {
          action: 'command_run',
          command: 'rm -rf build',
          result: null,
        },
        { status: pendingStatus, content: 'rm -rf build' }
      ),
      { executionProcessId: 'proc-1' }
    );
    expect(screen.getByTestId('pending-approval')).toBeTruthy();
    expect(stubs.pendingApproval).toHaveBeenCalledWith(
      expect.objectContaining({
        pendingStatus,
        executionProcessId: 'proc-1',
        questions: undefined,
      })
    );
    // Details are shown without a click.
    expect(screen.getByText('conversation.args')).toBeTruthy();
  });

  it('does not wrap a tool that is not awaiting approval', () => {
    renderEntry(
      toolUse({ action: 'search', query: 'x' }, { content: 'search x' })
    );
    expect(screen.queryByTestId('pending-approval')).toBeNull();
  });
});

describe('file edits', () => {
  it('renders one FileChangeRenderer per change with keyed expansion', () => {
    render(
      <DisplayConversationEntry
        entry={toolUse({
          action: 'file_edit',
          path: 'src/a.ts',
          changes: [{ action: 'write', content: 'x' }, { action: 'delete' }],
        })}
        expansionKey="fe-1"
      />
    );
    expect(
      screen.getAllByTestId('file-change').map((e) => e.textContent)
    ).toEqual(['src/a.ts:write', 'src/a.ts:delete']);
    expect(stubs.fileChange.mock.calls.map((c) => c[0].expansionKey)).toEqual([
      'edit:fe-1:0',
      'edit:fe-1:1',
    ]);
    expect(stubs.fileChange.mock.calls[0][0]).toMatchObject({
      defaultExpanded: false,
      forceExpanded: false,
      statusAppearance: 'default',
    });
  });

  it.each([
    [{ status: 'denied', reason: null }, 'denied'],
    [{ status: 'timed_out' }, 'timed_out'],
  ] as const)(
    'passes %o through as the %s appearance',
    (status, appearance) => {
      renderEntry(
        toolUse(
          {
            action: 'file_edit',
            path: 'a',
            changes: [{ action: 'delete' }],
          },
          { status: status as ToolStatus }
        )
      );
      expect(stubs.fileChange.mock.calls[0][0].statusAppearance).toBe(
        appearance
      );
    }
  );

  it('force-expands edits awaiting approval', () => {
    renderEntry(
      toolUse(
        { action: 'file_edit', path: 'a', changes: [{ action: 'delete' }] },
        { status: pendingStatus }
      )
    );
    expect(stubs.fileChange.mock.calls[0][0]).toMatchObject({
      defaultExpanded: true,
      forceExpanded: true,
    });
  });
});

describe('plan presentation', () => {
  it('starts expanded and collapses on header click', () => {
    renderEntry(toolUse({ action: 'plan_presentation', plan: '1. do it' }));
    expect(screen.getByTestId('markdown').textContent).toBe('1. do it');
    const header = screen.getByRole('button');
    expect(header.getAttribute('title')).toBe('conversation.planToggle.hide');
    fireEvent.click(header);
    expect(screen.queryByTestId('markdown')).toBeNull();
    expect(header.getAttribute('title')).toBe('conversation.planToggle.show');
  });

  it('uses the red tone when the plan was denied', () => {
    const { container } = renderEntry(
      toolUse(
        { action: 'plan_presentation', plan: 'p' },
        { status: { status: 'denied', reason: 'no' } }
      )
    );
    expect(container.querySelector('.border-red-400\\/40')).not.toBeNull();
  });

  it('uses the amber tone when the plan timed out', () => {
    const { container } = renderEntry(
      toolUse(
        { action: 'plan_presentation', plan: 'p' },
        { status: { status: 'timed_out' } }
      )
    );
    expect(container.querySelector('.border-amber-400\\/40')).not.toBeNull();
  });
});

describe('script tool calls', () => {
  const script = (tool_name: string, code: number | null) =>
    toolUse(
      {
        action: 'command_run',
        command: './setup.sh',
        result:
          code === null
            ? null
            : {
                exit_status: { type: 'exit_code', code },
                output: 'see https://example.com',
              },
      },
      { tool_name, content: tool_name }
    );

  it.each([
    ['Setup Script', 'setup'],
    ['Cleanup Script', 'cleanup'],
    ['Archive Script', 'archive'],
    ['Tool Install Script', 'dev_server'],
  ])('offers a fix for a failed %s and opens the fixer', (name, scriptType) => {
    stubs.repos = [{ id: 'repo-1' }];
    renderEntry(script(name, 1), { taskAttempt: workspace() });
    fireEvent.click(screen.getByText('conversation.fixScript'));
    expect(stubs.scriptFixerShow).toHaveBeenCalledWith({
      scriptType,
      repos: [{ id: 'repo-1' }],
      workspaceId: 'ws-1',
      sessionId: 'sess-1',
      initialRepoId: 'repo-1',
    });
  });

  it('lets the user pick a repo when the workspace has several', () => {
    stubs.repos = [{ id: 'r1' }, { id: 'r2' }];
    renderEntry(script('Setup Script', 2), { taskAttempt: workspace() });
    fireEvent.click(screen.getByText('conversation.fixScript'));
    expect(stubs.scriptFixerShow.mock.calls[0][0].initialRepoId).toBe(
      undefined
    );
  });

  it.each([
    ['the script succeeded', 0, [{ id: 'r1' }], true],
    ['the script is still running', null, [{ id: 'r1' }], true],
    ['the workspace has no repos', 1, [], true],
    ['there is no attempt', 1, [{ id: 'r1' }], false],
  ])('offers no fix when %s', (_, code, repos, withAttempt) => {
    stubs.repos = repos;
    renderEntry(
      script('Setup Script', code),
      withAttempt ? { taskAttempt: workspace() } : {}
    );
    expect(screen.queryByText('conversation.fixScript')).toBeNull();
  });

  it('shows Tool Install Script output expanded by default', () => {
    renderEntry(script('Tool Install Script', 0));
    expect(screen.getByText('conversation.output')).toBeTruthy();
  });

  it('keeps other script output collapsed by default', () => {
    renderEntry(script('Setup Script', 0));
    expect(screen.queryByText('conversation.output')).toBeNull();
  });
});
