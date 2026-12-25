import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { makeTask } from '@/test/fixtures';
import { buildKanbanColumns } from '@/utils/kanbanBoard';
import { readPhoneBoardTab } from '@/utils/phoneBoardTab';
import type { TaskWithAttemptStatus } from 'shared/types';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

// Stands in for the real menu, which needs routing and the project context.
// It still reports clicks the way the real trigger must: without letting them
// reach the row underneath.
vi.mock('@/components/ui/actions-dropdown', () => ({
  ActionsDropdown: ({ task }: { task: TaskWithAttemptStatus }) => (
    <button
      aria-label={`Actions for ${task.id}`}
      onClick={(e) => e.stopPropagation()}
    />
  ),
}));

vi.mock('@/hooks', () => ({ useNavigateWithSearch: () => vi.fn() }));
vi.mock('@/lib/api', () => ({ attemptsApi: { get: vi.fn() } }));

import TaskStatusList from './TaskStatusList';

const TASKS = [
  makeTask({ id: 'todo-1', title: 'Write the plan', status: 'todo' }),
  makeTask({
    id: 'todo-2',
    title: 'Name the thing',
    status: 'todo',
    position: 1,
  }),
  makeTask({ id: 'prog-1', title: 'Build it', status: 'inprogress' }),
  makeTask({ id: 'rev-1', title: 'Check it', status: 'inreview' }),
];

const setup = (
  tasks: TaskWithAttemptStatus[] = TASKS,
  props: { onCreateTask?: (() => void) | null; projectId?: string } = {}
) => {
  const onViewTaskDetails = vi.fn();
  const onCreateTask =
    props.onCreateTask === null ? undefined : (props.onCreateTask ?? vi.fn());
  const view = render(
    <TaskStatusList
      columns={buildKanbanColumns(tasks, '')}
      onViewTaskDetails={onViewTaskDetails}
      onCreateTask={onCreateTask}
      projectId={props.projectId ?? 'project-1'}
    />
  );
  return { onViewTaskDetails, onCreateTask, ...view };
};

const tab = (name: RegExp) => screen.getByRole('tab', { name });
const selectedTab = () => screen.getByRole('tab', { selected: true });
const panel = () => screen.getByRole('tabpanel');
const rowTitles = () =>
  within(panel())
    .queryAllByRole('heading')
    .map((h) => h.textContent);

afterEach(() => {
  cleanup();
  sessionStorage.clear();
});

describe('TaskStatusList tabs', () => {
  it('has one tab per status, in board order, each with its count', () => {
    setup();
    expect(screen.getAllByRole('tab').map((t) => t.textContent)).toEqual([
      'To Do2',
      'In Progress1',
      'In Review1',
      'Done0',
      'Cancelled0',
    ]);
  });

  it('opens on the tasks waiting for review', () => {
    setup();
    expect(selectedTab().textContent).toContain('In Review');
    expect(rowTitles()).toEqual(['Check it']);
  });

  it('opens on work in progress when nothing awaits review', () => {
    setup(TASKS.filter((t) => t.status !== 'inreview'));
    expect(selectedTab().textContent).toContain('In Progress');
  });

  it('shows only the tasks of the tab that is open', () => {
    setup();
    fireEvent.click(tab(/To Do/));

    expect(selectedTab().textContent).toContain('To Do');
    expect(rowTitles()).toEqual(['Write the plan', 'Name the thing']);
  });

  it('selects exactly one tab at a time', () => {
    setup();
    fireEvent.click(tab(/Done/));
    expect(screen.getAllByRole('tab', { selected: true })).toHaveLength(1);
  });

  it('ties the panel to the open tab for screen readers', () => {
    setup();
    fireEvent.click(tab(/To Do/));
    expect(panel().getAttribute('aria-labelledby')).toBe(selectedTab().id);
    expect(selectedTab().getAttribute('aria-controls')).toBe(panel().id);
  });

  it('moves between tabs with the arrow keys, wrapping at the ends', () => {
    setup();
    fireEvent.click(tab(/Cancelled/));

    fireEvent.keyDown(selectedTab(), { key: 'ArrowRight' });
    expect(selectedTab().textContent).toContain('To Do');

    fireEvent.keyDown(selectedTab(), { key: 'ArrowLeft' });
    expect(selectedTab().textContent).toContain('Cancelled');

    fireEvent.keyDown(selectedTab(), { key: 'ArrowLeft' });
    expect(selectedTab().textContent).toContain('Done');
  });

  it('leaves other keys alone', () => {
    setup();
    const before = selectedTab().textContent;
    fireEvent.keyDown(selectedTab(), { key: 'ArrowDown' });
    fireEvent.keyDown(selectedTab(), { key: 'a' });
    expect(selectedTab().textContent).toBe(before);
  });

  it('keeps only the open tab in the tab order', () => {
    setup();
    const focusable = screen
      .getAllByRole('tab')
      .filter((t) => t.getAttribute('tabindex') === '0');
    expect(focusable).toEqual([selectedTab()]);
  });
});

describe('TaskStatusList rows', () => {
  it('opens a task when its row is tapped', () => {
    const { onViewTaskDetails } = setup();
    fireEvent.click(screen.getByText('Check it'));
    expect(onViewTaskDetails).toHaveBeenCalledTimes(1);
    expect(onViewTaskDetails.mock.calls[0][0].id).toBe('rev-1');
  });

  it('opens a task from the keyboard', () => {
    const { onViewTaskDetails } = setup();
    const row = within(panel()).getByRole('button', { name: /Check it/ });

    fireEvent.keyDown(row, { key: 'Enter' });
    fireEvent.keyDown(row, { key: ' ' });
    fireEvent.keyDown(row, { key: 'x' });

    expect(onViewTaskDetails).toHaveBeenCalledTimes(2);
  });

  it('does not open the task when its menu is used', () => {
    const { onViewTaskDetails } = setup();
    const menu = screen.getByRole('button', { name: 'Actions for rev-1' });

    fireEvent.click(menu);
    // Enter on the menu button belongs to the menu, not the row around it.
    fireEvent.keyDown(menu, { key: 'Enter' });

    expect(onViewTaskDetails).not.toHaveBeenCalled();
  });

  it('shows the description under the title', () => {
    setup([
      makeTask({
        id: 'a',
        status: 'inreview',
        description: 'Needs a careful read',
      }),
    ]);
    expect(within(panel()).queryByText('Needs a careful read')).not.toBeNull();
  });

  it('prefers the agent status summary to the description', () => {
    setup([
      makeTask({
        id: 'a',
        status: 'inreview',
        description: 'Original ask',
        status_summary: 'PR open, CI green',
      }),
    ]);
    expect(within(panel()).queryByText('PR open, CI green')).not.toBeNull();
    expect(within(panel()).queryByText('Original ask')).toBeNull();
  });

  it('follows the board as tasks change status', () => {
    const { rerender, onViewTaskDetails, onCreateTask } = setup();
    expect(rowTitles()).toEqual(['Check it']);

    const moved = TASKS.map((t) =>
      t.id === 'prog-1' ? { ...t, status: 'inreview' as const } : t
    );
    rerender(
      <TaskStatusList
        columns={buildKanbanColumns(moved, '')}
        onViewTaskDetails={onViewTaskDetails}
        onCreateTask={onCreateTask}
        projectId="project-1"
      />
    );

    expect(rowTitles()).toEqual(['Build it', 'Check it']);
    expect(tab(/In Review/).textContent).toBe('In Review2');
    expect(tab(/In Progress/).textContent).toBe('In Progress0');
  });

  it('stays on its tab when the last task leaves it', () => {
    const { rerender, onViewTaskDetails } = setup();
    rerender(
      <TaskStatusList
        columns={buildKanbanColumns(
          TASKS.filter((t) => t.status !== 'inreview'),
          ''
        )}
        onViewTaskDetails={onViewTaskDetails}
        projectId="project-1"
      />
    );
    // Jumping to another tab under the user's finger would be worse than an
    // empty list.
    expect(selectedTab().textContent).toContain('In Review');
    expect(within(panel()).queryByText('phoneBoard.empty')).not.toBeNull();
  });
});

describe('TaskStatusList empty tab', () => {
  it('says the tab is empty and offers a new task', () => {
    const { onCreateTask } = setup();
    fireEvent.click(tab(/Done/));

    expect(rowTitles()).toEqual([]);
    expect(within(panel()).queryByText('phoneBoard.empty')).not.toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'phoneBoard.newTask' }));
    expect(onCreateTask).toHaveBeenCalledTimes(1);
  });

  it('offers no new-task button when tasks cannot be created', () => {
    setup(TASKS, { onCreateTask: null });
    fireEvent.click(tab(/Done/));
    expect(
      screen.queryByRole('button', { name: 'phoneBoard.newTask' })
    ).toBeNull();
  });
});

describe('TaskStatusList tab memory', () => {
  it('comes back to the tab that was open', () => {
    const first = setup();
    fireEvent.click(tab(/To Do/));
    first.unmount();

    // e.g. after opening a task and going back to the board.
    setup();
    expect(selectedTab().textContent).toContain('To Do');
  });

  it('remembers per project', () => {
    const first = setup(TASKS, { projectId: 'project-1' });
    fireEvent.click(tab(/Done/));
    first.unmount();

    setup(TASKS, { projectId: 'project-2' });
    expect(selectedTab().textContent).toContain('In Review');
    expect(readPhoneBoardTab('project-1')).toBe('done');
  });

  it('remembers a tab chosen with the keyboard too', () => {
    const first = setup();
    fireEvent.keyDown(selectedTab(), { key: 'ArrowRight' });
    first.unmount();

    setup();
    expect(selectedTab().textContent).toContain('Done');
  });
});
