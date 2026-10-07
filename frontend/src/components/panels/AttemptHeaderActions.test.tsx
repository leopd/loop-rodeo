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

vi.mock('posthog-js/react', () => ({ usePostHog: () => undefined }));

vi.mock('../ui/actions-dropdown', () => ({ ActionsDropdown: () => null }));

const scroll = vi.hoisted(() => ({
  value: null as { scrollToBottom: () => void } | null,
}));

vi.mock('@/contexts/ConversationScrollContext', () => ({
  useConversationScroll: () => scroll.value,
}));

import { AttemptHeaderActions } from './AttemptHeaderActions';

const store = () => useTurnCollapseStore.getState();

const turns = (...specs: [string, number][]) =>
  specs.map(([key, hiddenCount]) => ({ key, hiddenCount }));

const task = { id: 't1' } as TaskWithAttemptStatus;

const renderHeader = () =>
  render(<AttemptHeaderActions onClose={() => {}} task={task} />);

const collapseAll = () =>
  screen.queryByRole('button', { name: 'attemptHeaderActions.collapseAll' });
const expandAll = () =>
  screen.queryByRole('button', { name: 'attemptHeaderActions.expandAll' });

beforeEach(() => {
  scroll.value = null;
  act(() => store().reset());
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
    act(() => store().setTurns(turns(['u1', 0])));
    renderHeader();

    expect(collapseAll()).toBeNull();
  });

  it('shows both controls once some turn has entries', () => {
    act(() => store().setTurns(turns(['u1', 0], ['u2', 3])));
    renderHeader();

    expect(collapseAll()).not.toBeNull();
    expect(expandAll()).not.toBeNull();
  });

  it('appears when entries arrive while the header is mounted', () => {
    renderHeader();
    expect(collapseAll()).toBeNull();

    act(() => store().setTurns(turns(['u1', 2])));

    expect(collapseAll()).not.toBeNull();
  });

  it('collapses every turn when collapse-all is clicked', () => {
    act(() => store().setTurns(turns(['u1', 2], ['u2', 3])));
    renderHeader();

    act(() => collapseAll()?.click());

    expect(store().collapsed).toEqual({ u1: true, u2: true });
  });

  it('expands every turn when expand-all is clicked', () => {
    act(() => store().setTurns(turns(['u1', 2], ['u2', 3])));
    renderHeader();

    act(() => collapseAll()?.click());
    act(() => expandAll()?.click());

    expect(store().collapsed).toEqual({ u1: false, u2: false });
  });

  it('stays available while everything is collapsed', () => {
    // Otherwise collapse-all would be a one-way door: the control that undoes
    // it has to survive its own effect.
    act(() => store().setTurns(turns(['u1', 2])));
    renderHeader();

    act(() => collapseAll()?.click());

    expect(expandAll()).not.toBeNull();
  });

  it('clears the scroll anchor so collapse-all keeps the top of the viewport', () => {
    act(() => store().setTurns(turns(['u1', 2], ['u2', 3])));
    renderHeader();
    act(() => store().toggleTurn('u1'));

    act(() => collapseAll()?.click());

    expect(store().anchorKey).toBeNull();
  });

  it('disappears when the attempt resets', () => {
    act(() => store().setTurns(turns(['u1', 2])));
    renderHeader();

    act(() => store().reset());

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
