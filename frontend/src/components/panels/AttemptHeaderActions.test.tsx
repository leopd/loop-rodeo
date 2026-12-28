import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { useTurnCollapseStore } from '@/stores/useTurnCollapseStore';
import type { TaskWithAttemptStatus } from 'shared/types';

// The collapse controls are the only thing under test here; the rest of the
// header drags in routing, analytics and a dropdown that have nothing to do
// with them.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

const posthog = vi.hoisted(() => ({
  value: undefined as { capture: (...args: unknown[]) => void } | undefined,
}));
vi.mock('posthog-js/react', () => ({ usePostHog: () => posthog.value }));

vi.mock('../ui/actions-dropdown', () => ({ ActionsDropdown: () => null }));

const scroll = vi.hoisted(() => ({
  value: null as { scrollToBottom: () => void } | null,
}));

vi.mock('@/contexts/ConversationScrollContext', () => ({
  useConversationScroll: () => scroll.value,
}));

const showOpenFile = vi.hoisted(() => vi.fn());
vi.mock('@/components/dialogs/tasks/OpenFileDialog', () => ({
  OpenFileDialog: { show: showOpenFile },
}));

import { AttemptHeaderActions } from './AttemptHeaderActions';
import type { WorkspaceWithSession } from '@/types/attempt';

const store = () => useTurnCollapseStore.getState();

/** The conversation list reporting what it is showing. */
const describeConversation = (hasTurns: boolean, lastTurnKey = 'u2') =>
  store().describe('attempt-1', { hasTurns, lastTurnKey });

const task = { id: 't1' } as TaskWithAttemptStatus;

const renderHeader = () =>
  render(<AttemptHeaderActions onClose={() => {}} task={task} />);

const collapseAll = () =>
  screen.queryByRole('button', { name: 'attemptHeaderActions.collapseAll' });
const expandAll = () =>
  screen.queryByRole('button', { name: 'attemptHeaderActions.expandAll' });

beforeEach(() => {
  scroll.value = null;
  posthog.value = undefined;
  act(() => store().reset('attempt-1'));
});

// Globals are off, so Testing Library's automatic cleanup never registers and
// an earlier header would stay mounted and subscribed to the collapse store.
afterEach(cleanup);

describe('AttemptHeaderActions collapse controls', () => {
  it('offers no controls before any entries have arrived', () => {
    renderHeader();

    expect(collapseAll()).toBeNull();
    expect(expandAll()).toBeNull();
  });

  it('offers no controls for a conversation with nothing to hide', () => {
    // A lone prompt still waiting on its response isn't worth a button.
    act(() => describeConversation(false));
    renderHeader();

    expect(collapseAll()).toBeNull();
  });

  it('shows both controls once some turn has entries', () => {
    act(() => describeConversation(true));
    renderHeader();

    expect(collapseAll()).not.toBeNull();
    expect(expandAll()).not.toBeNull();
  });

  it('appears when entries arrive while the header is mounted', () => {
    renderHeader();
    expect(collapseAll()).toBeNull();

    act(() => describeConversation(true));

    expect(collapseAll()).not.toBeNull();
  });

  it('ignores a conversation that is not the one on screen', () => {
    // A list the user has navigated away from can still be reporting.
    renderHeader();

    act(() =>
      store().describe('attempt-0', { hasTurns: true, lastTurnKey: 'x1' })
    );

    expect(collapseAll()).toBeNull();
  });

  it('collapses every turn when collapse-all is clicked', () => {
    act(() => describeConversation(true));
    renderHeader();

    act(() => collapseAll()?.click());

    // Older turns by rule, the latest by name.
    expect(store().collapseOlder).toBe(true);
    expect(store().overrides).toEqual({ u2: true });
  });

  it('expands every turn when expand-all is clicked', () => {
    act(() => describeConversation(true));
    renderHeader();

    act(() => collapseAll()?.click());
    act(() => expandAll()?.click());

    expect(store().collapseOlder).toBe(false);
    expect(store().overrides).toEqual({});
  });

  it('tells the list to re-filter on each click', () => {
    act(() => describeConversation(true));
    renderHeader();

    act(() => collapseAll()?.click());
    act(() => expandAll()?.click());

    expect(store().revision).toBe(2);
  });

  it('clears the scroll anchor so collapse-all keeps the top of the viewport', () => {
    act(() => describeConversation(true));
    renderHeader();
    act(() => store().setTurnCollapsed('u1', false));

    act(() => collapseAll()?.click());

    expect(store().anchorKey).toBeNull();
  });

  it('disappears when the conversation goes away', () => {
    act(() => describeConversation(true));
    renderHeader();

    act(() => store().release('attempt-1'));

    expect(collapseAll()).toBeNull();
  });
});

describe('AttemptHeaderActions scroll-to-bottom', () => {
  it('is absent without a conversation to scroll', () => {
    renderHeader();
    expect(
      screen.queryByRole('button', { name: 'Scroll to bottom' })
    ).toBeNull();
  });

  it('calls into the conversation when clicked', () => {
    const scrollToBottom = vi.fn();
    scroll.value = { scrollToBottom };
    renderHeader();

    act(() => screen.getByRole('button', { name: 'Scroll to bottom' }).click());

    expect(scrollToBottom).toHaveBeenCalled();
  });
});

describe('AttemptHeaderActions open file', () => {
  const openFile = () =>
    screen.queryByRole('button', { name: 'attemptHeaderActions.openFile' });

  it('opens the quick-open dialog for the attempt', () => {
    showOpenFile.mockReset();
    render(
      <AttemptHeaderActions
        onClose={() => {}}
        task={task}
        attempt={{ id: 'a1' } as WorkspaceWithSession}
      />
    );
    act(() => openFile()!.click());
    expect(showOpenFile).toHaveBeenCalledWith({ attemptId: 'a1' });
  });

  it('is not offered without an attempt', () => {
    renderHeader();
    expect(openFile()).toBeNull();
  });
});

describe('AttemptHeaderActions layout mode', () => {
  const renderWithMode = (mode: 'diffs' | null, onModeChange = vi.fn()) => {
    render(
      <AttemptHeaderActions
        onClose={() => {}}
        task={task}
        mode={mode}
        onModeChange={onModeChange}
      />
    );
    return onModeChange;
  };
  const item = (label: 'Diffs') => screen.getByLabelText(label);

  it('has no mode toggles without a mode handler', () => {
    renderHeader();
    expect(screen.queryByLabelText('Layout mode')).toBeNull();
  });

  it('switches to diffs and records it', () => {
    const capture = vi.fn();
    posthog.value = { capture };
    const onModeChange = renderWithMode(null);
    act(() => item('Diffs').click());
    expect(onModeChange).toHaveBeenCalledWith('diffs');
    expect(capture).toHaveBeenCalledWith(
      'diffs_navigated',
      expect.objectContaining({ trigger: 'button' })
    );
  });

  it('closes the view when the active toggle is clicked again', () => {
    const capture = vi.fn();
    posthog.value = { capture };
    const onModeChange = renderWithMode('diffs');
    act(() => item('Diffs').click());
    expect(onModeChange).toHaveBeenCalledWith(null);
    expect(capture).toHaveBeenCalledWith(
      'view_closed',
      expect.objectContaining({ from_view: 'diffs' })
    );
  });

  it('still switches mode without analytics', () => {
    const onModeChange = renderWithMode(null);
    act(() => item('Diffs').click());
    expect(onModeChange).toHaveBeenCalledWith('diffs');
  });
});
