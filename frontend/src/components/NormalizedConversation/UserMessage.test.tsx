import { act, cleanup, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import { TurnCollapseProvider } from '@/contexts/TurnCollapseContext';
import type { TurnView } from '@/lib/conversationTurns';
import { useTurnCollapseStore } from '@/stores/useTurnCollapseStore';

// UserMessage drags in the editor, config and retry machinery; none of it has
// anything to do with the collapse toggle, so stub it all out.
vi.mock('@/components/ui/wysiwyg', async () => {
  const React = await import('react');
  return {
    default: ({ value }: { value: string }) =>
      React.createElement('div', { 'data-testid': 'prompt-body' }, value),
  };
});

vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ capabilities: {} }),
}));

vi.mock('@/contexts/RetryUiContext', () => ({
  useRetryUi: () => ({
    activeRetryProcessId: null,
    setActiveRetryProcessId: () => {},
    isProcessGreyed: () => false,
  }),
}));

vi.mock('@/hooks/useAttemptExecution', () => ({
  useAttemptExecution: () => ({ isAttemptRunning: false }),
}));

vi.mock('./RetryEditorInline', () => ({ RetryEditorInline: () => null }));

vi.mock('@/contexts/ExecutionProcessesContext', () => ({
  useExecutionProcessesContext: () => ({
    executionProcessesByIdAll: {
      p1: {
        id: 'p1',
        started_at: new Date(Date.now() - 5 * 60_000).toISOString(),
      },
    },
  }),
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { count?: number }) =>
      opts?.count === undefined ? key : `${key}:${opts.count}`,
  }),
}));

import UserMessage from './UserMessage';

const store = () => useTurnCollapseStore.getState();

const toggle = () => screen.queryByRole('button', { expanded: undefined });

/**
 * Render a prompt the way the conversation list does: inside the provider that
 * carries the turns as they are currently rendered.
 */
const renderPrompt = (
  turns: TurnView[],
  props: { content?: string; turnKey?: string } = { turnKey: 'u1' }
) =>
  render(
    <TurnCollapseProvider turns={new Map(turns.map((t) => [t.key, t]))}>
      <UserMessage content={props.content ?? 'hello'} turnKey={props.turnKey} />
    </TurnCollapseProvider>
  );

const open = (key: string, hiddenCount: number): TurnView => ({
  key,
  collapsed: false,
  hiddenCount,
});
const shut = (key: string, hiddenCount: number): TurnView => ({
  key,
  collapsed: true,
  hiddenCount,
});

beforeEach(() => {
  cleanup();
  act(() => store().reset('attempt-1'));
});

describe('UserMessage collapse toggle', () => {
  it('offers no toggle when the prompt has no response yet', () => {
    renderPrompt([open('u1', 0)]);

    expect(screen.queryByRole('button')).toBeNull();
  });

  it('offers no toggle for an empty turn even when it counts as collapsed', () => {
    // Under the default every older turn is collapsed, including one whose
    // agent never produced anything. There is nothing to reveal, so no caret.
    renderPrompt([shut('u1', 0)]);

    expect(screen.queryByRole('button')).toBeNull();
  });

  it('offers no toggle when the entry is not a turn at all', () => {
    renderPrompt([open('u1', 4)], { turnKey: 'ghost' });

    expect(screen.queryByRole('button')).toBeNull();
  });

  it('offers no toggle without a turn key', () => {
    renderPrompt([open('u1', 4)], {});

    expect(screen.queryByRole('button')).toBeNull();
  });

  it('offers no toggle outside a conversation list', () => {
    // No provider: the prompt is being shown somewhere that doesn't do turns.
    render(<UserMessage content="hello" turnKey="u1" />);

    expect(screen.queryByRole('button')).toBeNull();
  });

  it('shows an expanded toggle once the turn has entries to hide', () => {
    renderPrompt([open('u1', 4)]);

    expect(toggle()).not.toBeNull();
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true');
  });

  it('shows a collapsed toggle, with the count, for a collapsed turn', () => {
    renderPrompt([shut('u1', 4)]);

    expect(toggle()?.getAttribute('aria-expanded')).toBe('false');
    expect(toggle()?.textContent).toContain('conversation.turn.hidden:4');
  });

  it('asks for the turn to be collapsed when clicked, and anchors on it', () => {
    renderPrompt([open('u1', 4)]);

    act(() => toggle()?.click());

    expect(store().overrides.u1).toBe(true);
    expect(store().anchorKey).toBe('u1');
    expect(store().revision).toBe(1);
  });

  it('asks for a collapsed turn to be expanded when clicked', () => {
    renderPrompt([shut('u1', 4)]);

    act(() => toggle()?.click());

    expect(store().overrides.u1).toBe(false);
  });

  it('acts on what is rendered, not on what the store last heard', () => {
    // The turn is collapsed by the default rule, with no override on record.
    // A click must open it — flipping an absent override would close it again.
    expect(store().overrides.u1).toBeUndefined();
    renderPrompt([shut('u1', 4)]);

    act(() => toggle()?.click());

    expect(store().overrides.u1).toBe(false);
  });

  it('follows the turns it is given', () => {
    const { rerender } = renderPrompt([open('u1', 4)]);

    rerender(
      <TurnCollapseProvider turns={new Map([['u1', shut('u1', 9)]])}>
        <UserMessage content="hello" turnKey="u1" />
      </TurnCollapseProvider>
    );

    expect(toggle()?.getAttribute('aria-expanded')).toBe('false');
    expect(toggle()?.textContent).toContain('conversation.turn.hidden:9');
  });

  it('keeps the prompt itself readable when the turn is collapsed', () => {
    // The whole point of collapsing the response is that the prompt stays put
    // as something to scroll to.
    renderPrompt([shut('u1', 4)], { content: 'find the bug', turnKey: 'u1' });

    expect(screen.getByTestId('prompt-body').textContent).toBe('find the bug');
  });
});

describe('UserMessage send time', () => {
  const sentAt = () => document.querySelector('time');

  it('shows when the prompt was sent, next to the toggle', () => {
    render(
      <TurnCollapseProvider turns={new Map([['u1', open('u1', 4)]])}>
        <UserMessage content="hello" turnKey="u1" executionProcessId="p1" />
      </TurnCollapseProvider>
    );

    expect(sentAt()?.textContent).toBe('5m ago');
    expect(toggle()).not.toBeNull();
  });

  it('shows it for a prompt with nothing to collapse', () => {
    render(<UserMessage content="hello" executionProcessId="p1" />);

    expect(sentAt()?.textContent).toBe('5m ago');
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('shows nothing without a process to date it by', () => {
    renderPrompt([open('u1', 4)]);

    expect(sentAt()).toBeNull();
  });
});
