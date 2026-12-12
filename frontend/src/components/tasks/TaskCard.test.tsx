import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
  KanbanBoard,
  KanbanCards,
  KanbanProvider,
} from '@/components/ui/shadcn-io/kanban';
import { makeTask } from '@/test/fixtures';
import {
  drag,
  emptySpaceIn,
  installFakeLayout,
  layoutKanban,
  settleDrags,
} from '@/test/dnd';
import type { TaskWithAttemptStatus } from 'shared/types';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock('@/components/ui/actions-dropdown', () => ({
  ActionsDropdown: () => null,
}));

const navigate = vi.hoisted(() => vi.fn());
vi.mock('@/hooks', () => ({ useNavigateWithSearch: () => navigate }));

const getAttempt = vi.hoisted(() => vi.fn());
vi.mock('@/lib/api', () => ({ attemptsApi: { get: getAttempt } }));

import { TaskCard } from './TaskCard';

const renderCard = (
  task: TaskWithAttemptStatus,
  props: { isOpen?: boolean; onViewDetails?: () => void } = {}
) => {
  const onViewDetails = props.onViewDetails ?? vi.fn();
  const onDragEnd = vi.fn();
  const { container } = render(
    <KanbanProvider onDragEnd={onDragEnd}>
      <KanbanBoard id="todo">
        <KanbanCards items={[task.id]}>
          <TaskCard
            task={task}
            index={0}
            status="todo"
            onViewDetails={onViewDetails}
            isOpen={props.isOpen}
            projectId="project-1"
          />
        </KanbanCards>
      </KanbanBoard>
      <KanbanBoard id="done">{null}</KanbanBoard>
    </KanbanProvider>
  );
  layoutKanban(container);
  return { onViewDetails, onDragEnd };
};

const cardEl = () => document.querySelector('[aria-roledescription]')!;
const parentButton = () =>
  screen.getByRole('button', { name: 'navigateToParent' });

beforeEach(() => {
  installFakeLayout();
  navigate.mockReset();
  getAttempt.mockReset();
  // jsdom implements neither of these.
  Element.prototype.scrollIntoView = vi.fn();
  vi.spyOn(window, 'requestAnimationFrame').mockImplementation((cb) => {
    cb(0);
    return 0;
  });
});

afterEach(async () => {
  cleanup();
  await settleDrags();
});

describe('TaskCard', () => {
  it('shows the title and a short description in full', () => {
    renderCard(makeTask({ title: 'Fix login', description: 'It breaks' }));

    expect(screen.getByText('Fix login')).not.toBeNull();
    expect(screen.getByText('It breaks')).not.toBeNull();
  });

  it('truncates a long description to 130 characters', () => {
    const description = 'x'.repeat(200);
    renderCard(makeTask({ description }));

    expect(screen.getByText(`${'x'.repeat(130)}...`)).not.toBeNull();
  });

  describe('status summary', () => {
    const pr = 'https://github.com/org/repo/pull/12';
    const withStatus = (status_summary: string) =>
      makeTask({ description: 'The original prompt', status_summary });
    const prLink = () => screen.getByRole('link', { name: '#12' });

    it('replaces the description once the agent has set one', () => {
      renderCard(withStatus(`PR open: [#12](${pr})`));

      expect(screen.queryByText('The original prompt')).toBeNull();
      expect(prLink().getAttribute('href')).toBe(pr);
      expect(prLink().getAttribute('target')).toBe('_blank');
      expect(prLink().parentElement!.textContent).toBe('PR open: #12');
    });

    it('is clamped by CSS, not cut, so a long note keeps its links', () => {
      renderCard(withStatus(`${'x'.repeat(300)} [#12](${pr})`));

      expect(prLink()).not.toBeNull();
      expect(prLink().parentElement!.className).toContain('line-clamp-3');
    });

    it('follows a link without opening the task', () => {
      const { onViewDetails } = renderCard(withStatus(`[#12](${pr})`));

      fireEvent.click(prLink());

      expect(onViewDetails).not.toHaveBeenCalled();
    });

    it('does not start a drag from a link', () => {
      const { onDragEnd } = renderCard(withStatus(`[#12](${pr})`));

      drag(prLink(), emptySpaceIn(1));

      expect(onDragEnd).not.toHaveBeenCalled();
    });
  });

  it('opens the task when clicked', () => {
    const task = makeTask();
    const { onViewDetails } = renderCard(task);

    fireEvent.click(cardEl());

    expect(onViewDetails).toHaveBeenCalledWith(task);
  });

  it('is draggable to another column', () => {
    const { onDragEnd } = renderCard(makeTask({ id: 't1' }));

    drag(cardEl(), emptySpaceIn(1));

    expect(onDragEnd).toHaveBeenCalledTimes(1);
    const { active, over } = onDragEnd.mock.calls[0][0];
    expect(active.id).toBe('t1');
    expect(over.id).toBe('done');
  });

  it('does not open the task when released from a drag', () => {
    const { onViewDetails } = renderCard(makeTask());

    drag(cardEl(), emptySpaceIn(1));
    fireEvent.click(cardEl());

    expect(onViewDetails).not.toHaveBeenCalled();
  });

  it('scrolls itself into view when opened', () => {
    renderCard(makeTask(), { isOpen: true });

    expect(Element.prototype.scrollIntoView).toHaveBeenCalledTimes(1);
  });

  it('does not scroll when closed', () => {
    renderCard(makeTask(), { isOpen: false });

    expect(Element.prototype.scrollIntoView).not.toHaveBeenCalled();
  });

  it('shows a spinner while an attempt is running', () => {
    renderCard(makeTask({ has_in_progress_attempt: true }));

    expect(cardEl().querySelector('.animate-spin')).not.toBeNull();
  });

  it('marks a task whose last attempt failed', () => {
    renderCard(makeTask({ last_attempt_failed: true }));

    expect(cardEl().querySelector('.text-destructive')).not.toBeNull();
  });

  it('shows a clock when a follow-up is scheduled', () => {
    renderCard(makeTask({ has_scheduled_follow_up: true }));

    expect(
      cardEl().querySelector('[aria-label="scheduledFollowUp"]')
    ).not.toBeNull();
  });

  it('shows no clock when nothing is scheduled', () => {
    renderCard(makeTask());

    expect(
      cardEl().querySelector('[aria-label="scheduledFollowUp"]')
    ).toBeNull();
  });

  describe('last activity', () => {
    const lastActive = () => cardEl().querySelector('time');

    afterEach(() => {
      vi.useRealTimers();
    });

    it('shows how long ago an agent last ran, with the exact time on hover', () => {
      vi.useFakeTimers({ now: new Date('2026-06-01T12:00:00Z') });
      renderCard(makeTask({ last_activity_at: '2026-06-01T11:55:00Z' }));

      expect(lastActive()?.textContent).toBe('5m ago');
      expect(lastActive()?.getAttribute('dateTime')).toBe(
        '2026-06-01T11:55:00Z'
      );
      expect(lastActive()?.getAttribute('title')).toBeTruthy();
    });

    it('keeps the label current as time passes', () => {
      vi.useFakeTimers({ now: new Date('2026-06-01T12:00:00Z') });
      renderCard(makeTask({ last_activity_at: '2026-06-01T11:55:00Z' }));

      act(() => {
        vi.advanceTimersByTime(60_000);
      });

      expect(lastActive()?.textContent).toBe('6m ago');
    });

    it('is absent for a task no agent has worked on', () => {
      renderCard(makeTask({ last_activity_at: null }));

      expect(lastActive()).toBeNull();
    });

    it('is hidden while an agent is running', () => {
      renderCard(
        makeTask({
          last_activity_at: '2026-06-01T11:55:00Z',
          has_in_progress_attempt: true,
        })
      );

      expect(lastActive()).toBeNull();
    });
  });

  describe('parent link', () => {
    const child = () =>
      makeTask({ id: 'child', parent_workspace_id: 'parent-ws' });

    it('is absent for a task with no parent', () => {
      renderCard(makeTask());

      expect(screen.queryByRole('button', { name: 'navigateToParent' })).toBe(
        null
      );
    });

    it("navigates to the parent's attempt without opening the card", async () => {
      getAttempt.mockResolvedValue({ task_id: 'parent-task' });
      const { onViewDetails } = renderCard(child());

      fireEvent.click(parentButton());

      await waitFor(() =>
        expect(navigate).toHaveBeenCalledWith(
          '/local-projects/project-1/tasks/parent-task/attempts/parent-ws'
        )
      );
      expect(getAttempt).toHaveBeenCalledWith('parent-ws');
      expect(onViewDetails).not.toHaveBeenCalled();
    });

    it('does not start a drag when pressed', () => {
      // The button stops pointerdown propagating so that dragging from it
      // doesn't pick up the whole card.
      const { onDragEnd } = renderCard(child());

      drag(parentButton(), emptySpaceIn(1));

      expect(onDragEnd).not.toHaveBeenCalled();
    });

    it('re-enables itself if the parent lookup fails', async () => {
      vi.spyOn(console, 'error').mockImplementation(() => {});
      getAttempt.mockRejectedValue(new Error('gone'));
      renderCard(child());

      await act(async () => {
        fireEvent.click(parentButton());
      });

      expect((parentButton() as HTMLButtonElement).disabled).toBe(false);
      expect(navigate).not.toHaveBeenCalled();
    });
  });
});
