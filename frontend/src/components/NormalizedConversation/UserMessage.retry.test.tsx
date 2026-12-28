import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { WorkspaceWithSession } from '@/types/attempt';

import { RetryUiProvider } from '@/contexts/RetryUiContext';
import UserMessage from './UserMessage';

// The retry ("edit and resend") flow is shared state across prompts: starting
// a retry on one prompt greys out every later one. So this drives two real
// UserMessages under the real RetryUiProvider, standing in only for the
// editor, the inline retry editor and the process list it orders by.

const h = vi.hoisted(() => ({
  capabilities: {} as Record<string, string[]>,
  running: false,
}));

vi.mock('@/components/ui/wysiwyg', () => ({
  default: ({ value, onEdit }: { value: string; onEdit?: () => void }) => (
    <div data-testid="prompt">
      {value}
      {onEdit && <button onClick={onEdit}>edit:{value}</button>}
    </div>
  ),
}));

vi.mock('./RetryEditorInline', () => ({
  RetryEditorInline: ({
    initialContent,
    executionProcessId,
    onCancelled,
  }: {
    initialContent: string;
    executionProcessId: string;
    onCancelled: () => void;
  }) => (
    <div data-testid="retry-editor">
      {executionProcessId}:{initialContent}
      <button onClick={onCancelled}>cancel</button>
    </div>
  ),
}));

vi.mock('./TurnTiming', () => ({ PromptTime: () => null }));

vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ capabilities: h.capabilities }),
}));

vi.mock('@/hooks/useAttemptExecution', () => ({
  useAttemptExecution: () => ({ isAttemptRunning: h.running }),
}));

vi.mock('@/contexts/ExecutionProcessesContext', () => ({
  useExecutionProcessesContext: () => ({
    executionProcessesAll: [{ id: 'p1' }, { id: 'p2' }],
  }),
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

const attempt = {
  id: 'ws-1',
  session: { id: 's1', executor: 'CLAUDE_CODE' },
} as WorkspaceWithSession;

const renderConversation = (taskAttempt: WorkspaceWithSession = attempt) =>
  render(
    <RetryUiProvider>
      <UserMessage
        content="first"
        executionProcessId="p1"
        taskAttempt={taskAttempt}
      />
      <UserMessage
        content="second"
        executionProcessId="p2"
        taskAttempt={taskAttempt}
      />
    </RetryUiProvider>
  );

/** The outer wrapper of the prompt whose text is `content`. */
const wrapperOf = (content: string) =>
  screen
    .getAllByTestId('prompt')
    .find((p) => p.firstChild?.textContent === content)!
    .closest('.bg-background')!.parentElement!;

beforeEach(() => {
  h.capabilities = { CLAUDE_CODE: ['SESSION_FORK'] };
  h.running = false;
});

afterEach(cleanup);

describe('retrying a prompt', () => {
  it('offers edit on each prompt when the agent can fork sessions', () => {
    renderConversation();
    expect(screen.getByText('edit:first')).toBeTruthy();
    expect(screen.getByText('edit:second')).toBeTruthy();
  });

  it('offers no edit when the agent cannot fork sessions', () => {
    h.capabilities = { CLAUDE_CODE: ['SETUP_HELPER'] };
    renderConversation();
    expect(screen.queryByText(/^edit:/)).toBeNull();
  });

  it('offers no edit while the attempt is running', () => {
    h.running = true;
    renderConversation();
    expect(screen.queryByText(/^edit:/)).toBeNull();
  });

  it('opens the retry editor in place and greys out later prompts', () => {
    renderConversation();
    fireEvent.click(screen.getByText('edit:first'));

    expect(screen.getByTestId('retry-editor').textContent).toContain(
      'p1:first'
    );
    expect(wrapperOf('second').className).toContain('opacity-50');
  });

  it('does not grey out earlier prompts when retrying a later one', () => {
    renderConversation();
    fireEvent.click(screen.getByText('edit:second'));

    expect(screen.getByTestId('retry-editor').textContent).toContain(
      'p2:second'
    );
    expect(wrapperOf('first').className).not.toContain('opacity-50');
  });

  it('restores the prompt and ungreys the rest on cancel', () => {
    renderConversation();
    fireEvent.click(screen.getByText('edit:first'));
    fireEvent.click(screen.getByText('cancel'));

    expect(screen.queryByTestId('retry-editor')).toBeNull();
    expect(wrapperOf('second').className).not.toContain('opacity-50');
    expect(screen.getByText('edit:first')).toBeTruthy();
  });
});
