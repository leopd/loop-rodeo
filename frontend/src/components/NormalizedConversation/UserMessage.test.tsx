import { act, cleanup, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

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

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { count?: number }) =>
      opts?.count === undefined ? key : `${key}:${opts.count}`,
  }),
}));

import UserMessage from './UserMessage';

const store = () => useTurnCollapseStore.getState();

const toggle = () => screen.queryByRole('button', { expanded: undefined });

beforeEach(() => {
  cleanup();
  act(() => store().reset());
});

describe('UserMessage collapse toggle', () => {
  it('offers no toggle when the prompt has no response yet', () => {
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 0 }]));
    render(<UserMessage content="hello" turnKey="u1" />);

    expect(screen.queryByRole('button')).toBeNull();
  });

  it('offers no toggle when the entry is not a turn at all', () => {
    render(<UserMessage content="hello" turnKey="ghost" />);
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('offers no toggle without a turn key', () => {
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 4 }]));
    render(<UserMessage content="hello" />);

    expect(screen.queryByRole('button')).toBeNull();
  });

  it('shows an expanded toggle once the turn has entries to hide', () => {
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 4 }]));
    render(<UserMessage content="hello" turnKey="u1" />);

    expect(toggle()).not.toBeNull();
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true');
  });

  it('collapses the turn when clicked, and anchors on it', () => {
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 4 }]));
    render(<UserMessage content="hello" turnKey="u1" />);

    act(() => toggle()?.click());

    expect(store().collapsed.u1).toBe(true);
    expect(store().anchorKey).toBe('u1');
    expect(toggle()?.getAttribute('aria-expanded')).toBe('false');
  });

  it('reports how much is hidden while collapsed', () => {
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 4 }]));
    render(<UserMessage content="hello" turnKey="u1" />);

    act(() => toggle()?.click());

    expect(toggle()?.textContent).toContain('conversation.turn.hidden:4');
  });

  it('expands again on a second click', () => {
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 4 }]));
    render(<UserMessage content="hello" turnKey="u1" />);

    act(() => toggle()?.click());
    act(() => toggle()?.click());

    expect(store().collapsed.u1).toBe(false);
    expect(toggle()?.getAttribute('aria-expanded')).toBe('true');
  });

  it('follows collapse-all without being clicked', () => {
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 4 }]));
    render(<UserMessage content="hello" turnKey="u1" />);

    act(() => store().setAllCollapsed(true));

    expect(toggle()?.getAttribute('aria-expanded')).toBe('false');
  });

  it('keeps the prompt itself readable when the turn is collapsed', () => {
    // The whole point of collapsing the response is that the prompt stays put
    // as something to scroll to.
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 4 }]));
    render(<UserMessage content="find the bug" turnKey="u1" />);

    act(() => toggle()?.click());

    expect(screen.getByTestId('prompt-body').textContent).toBe('find the bug');
  });

  it('keeps the badge through an emission that reports the turn as empty', () => {
    // This is what made the badge flicker: turn counts are recomputed on every
    // stream update, and the history hook emits prompts before their entries.
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 4 }]));
    render(<UserMessage content="hello" turnKey="u1" />);
    act(() => toggle()?.click());

    act(() => store().setTurns([{ key: 'u1', hiddenCount: 0 }]));

    expect(toggle()).not.toBeNull();
    expect(toggle()?.textContent).toContain('conversation.turn.hidden:4');
  });

  it('keeps the badge when the turn drops out of an emission entirely', () => {
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 4 }]));
    render(<UserMessage content="hello" turnKey="u1" />);
    act(() => toggle()?.click());

    act(() => store().setTurns([{ key: 'u2', hiddenCount: 1 }]));

    expect(toggle()).not.toBeNull();
    expect(store().collapsed.u1).toBe(true);
  });

  it('tracks a hidden count that grows while the agent works', () => {
    act(() => store().setTurns([{ key: 'u1', hiddenCount: 4 }]));
    render(<UserMessage content="hello" turnKey="u1" />);
    act(() => toggle()?.click());

    act(() => store().setTurns([{ key: 'u1', hiddenCount: 9 }]));

    expect(toggle()?.textContent).toContain('conversation.turn.hidden:9');
  });
});
