import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Task, Workspace } from 'shared/types';

const state = vi.hoisted(() => ({
  relationships: undefined as
    | { parent_task: Partial<Task> | null; children: Partial<Task>[] }
    | undefined,
  isLoading: false,
  isError: false,
}));
const spies = vi.hoisted(() => ({
  refetch: vi.fn(),
  openTaskForm: vi.fn(),
  navigate: vi.fn(),
}));

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({
    t: (key: string, opts?: { count?: number }) =>
      opts?.count !== undefined ? `${key}:${opts.count}` : key,
  }),
}));
vi.mock('@/hooks/useTaskRelationships', () => ({
  useTaskRelationships: () => ({
    data: state.relationships,
    isLoading: state.isLoading,
    isError: state.isError,
    refetch: spies.refetch,
  }),
}));
vi.mock('@/lib/openTaskForm', () => ({ openTaskForm: spies.openTaskForm }));

import { ViewRelatedTasksDialog } from './ViewRelatedTasksDialog';

const attempt = { id: 'att-1', branch: 'lr/feature' } as Workspace;

const show = async (withAttempt = true) => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  await act(async () => {
    void ViewRelatedTasksDialog.show({
      attemptId: 'att-1',
      projectId: 'p1',
      attempt: withAttempt ? attempt : null,
      onNavigateToTask: spies.navigate,
    });
  });
  await screen.findByText('viewRelatedTasksDialog.title');
};

const isOpen = () =>
  screen.queryByText('viewRelatedTasksDialog.title') !== null;
const addButton = () =>
  screen
    .getByText(/viewRelatedTasksDialog\.tasksCount/)
    .parentElement!.querySelector('button') as HTMLButtonElement;

beforeEach(() => {
  state.relationships = {
    parent_task: { id: 'parent', title: 'Parent task', description: 'Why' },
    children: [
      { id: 'c1', title: 'Child one', description: '  ' },
      { id: 'c2', title: '', description: null },
    ],
  };
  state.isLoading = false;
  state.isError = false;
  for (const spy of Object.values(spies)) spy.mockReset();
  spies.openTaskForm.mockResolvedValue(undefined);
});

afterEach(async () => {
  await act(async () => ViewRelatedTasksDialog.remove());
  cleanup();
});

describe('ViewRelatedTasksDialog', () => {
  it('lists the parent first, then the children', async () => {
    await show();
    expect(
      screen.getByText('viewRelatedTasksDialog.tasksCount:3')
    ).toBeTruthy();
    const rows = screen
      .getAllByRole('button')
      .filter((el) => el.tagName === 'TR');
    expect(rows.map((r) => r.textContent)).toEqual([
      'Parent taskWhy',
      // Blank titles and descriptions show a dash.
      'Child one—',
      '——',
    ]);
  });

  it('opens a task when its row is clicked, and closes', async () => {
    await show();
    fireEvent.click(screen.getByText('Child one'));
    expect(spies.navigate).toHaveBeenCalledWith('c1');
    await waitFor(() => expect(isOpen()).toBe(false));
  });

  it('says so when there are no related tasks', async () => {
    state.relationships = { parent_task: null, children: [] };
    await show();
    expect(screen.getByText('viewRelatedTasksDialog.empty')).toBeTruthy();
  });

  it('offers a retry when loading fails', async () => {
    state.isError = true;
    await show();
    expect(screen.getByText('viewRelatedTasksDialog.error')).toBeTruthy();
    fireEvent.click(
      screen.getByRole('button', { name: 'common:buttons.retry' })
    );
    expect(spies.refetch).toHaveBeenCalled();
  });

  it("creates a subtask from this attempt's branch", async () => {
    await show();
    fireEvent.click(addButton());
    await waitFor(() => expect(spies.openTaskForm).toHaveBeenCalled());
    expect(spies.openTaskForm).toHaveBeenCalledWith({
      mode: 'subtask',
      projectId: 'p1',
      parentTaskAttemptId: 'att-1',
      initialBaseBranch: 'lr/feature',
    });
    expect(isOpen()).toBe(false);
  });

  it('cannot create a subtask without an attempt', async () => {
    await show(false);
    expect(addButton().disabled).toBe(true);
  });
});
