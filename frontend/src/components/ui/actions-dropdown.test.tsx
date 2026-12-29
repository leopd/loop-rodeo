import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { makeTask } from '@/test/fixtures';
import type { WorkspaceWithSession } from '@/types/attempt';

// The real Radix menu is used here — it opens from the keyboard in jsdom —
// so what's tested is the menu a user gets. Only what the items reach out to
// is replaced.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));
const navigate = vi.hoisted(() => vi.fn());
vi.mock('react-router-dom', () => ({ useNavigate: () => navigate }));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'project-1' }),
}));
const openInEditor = vi.hoisted(() => vi.fn());
const openInEditorFor = vi.hoisted(() => vi.fn());
vi.mock('@/hooks/useOpenInEditor', () => ({
  useOpenInEditor: (attemptId?: string) => {
    openInEditorFor(attemptId);
    return openInEditor;
  },
}));
const editor = vi.hoisted(() => ({ enabled: true }));
vi.mock('@/hooks/useEditorEnabled', () => ({
  useEditorEnabled: () => editor.enabled,
}));

const openTaskForm = vi.hoisted(() => vi.fn());
vi.mock('@/lib/openTaskForm', () => ({ openTaskForm }));

const reorder = vi.hoisted(() => vi.fn());
vi.mock('@/lib/api', () => ({ tasksApi: { reorder } }));

const dialog = vi.hoisted(() => () => ({ show: vi.fn() }));
vi.mock('@/components/dialogs/tasks/DeleteTaskConfirmationDialog', () => ({
  DeleteTaskConfirmationDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/ViewProcessesDialog', () => ({
  ViewProcessesDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/ViewRelatedTasksDialog', () => ({
  ViewRelatedTasksDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/CreateAttemptDialog', () => ({
  CreateAttemptDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/GitActionsDialog', () => ({
  GitActionsDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/EditBranchNameDialog', () => ({
  EditBranchNameDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/OpenFileDialog', () => ({
  OpenFileDialog: dialog(),
}));

import { ActionsDropdown } from './actions-dropdown';
import { DropdownMenuItem } from './dropdown-menu';
import { DeleteTaskConfirmationDialog } from '@/components/dialogs/tasks/DeleteTaskConfirmationDialog';
import { ViewProcessesDialog } from '@/components/dialogs/tasks/ViewProcessesDialog';
import { ViewRelatedTasksDialog } from '@/components/dialogs/tasks/ViewRelatedTasksDialog';
import { CreateAttemptDialog } from '@/components/dialogs/tasks/CreateAttemptDialog';
import { GitActionsDialog } from '@/components/dialogs/tasks/GitActionsDialog';
import { EditBranchNameDialog } from '@/components/dialogs/tasks/EditBranchNameDialog';
import { OpenFileDialog } from '@/components/dialogs/tasks/OpenFileDialog';

const attempt = {
  id: 'attempt-1',
  branch: 'lr/1234-fix',
  session: { id: 'session-1' },
} as WorkspaceWithSession;

const trigger = () => screen.getByRole('button', { name: 'Actions' });
const open = () => {
  fireEvent.keyDown(trigger(), { key: 'Enter' });
  return screen.getByRole('menu');
};
const itemNames = (menu: HTMLElement) =>
  within(menu)
    .getAllByRole('menuitem')
    .map((item) => item.textContent);

beforeEach(() => {
  reorder.mockReset();
  reorder.mockResolvedValue({});
  openTaskForm.mockReset();
  navigate.mockReset();
  openInEditor.mockReset();
  for (const d of [
    DeleteTaskConfirmationDialog,
    ViewProcessesDialog,
    ViewRelatedTasksDialog,
    CreateAttemptDialog,
    GitActionsDialog,
    EditBranchNameDialog,
  ]) {
    vi.mocked(d.show).mockReset();
  }
  editor.enabled = true;
});

afterEach(cleanup);

describe('ActionsDropdown "Move to"', () => {
  it('offers every status except the one the task is in', () => {
    render(<ActionsDropdown task={makeTask({ status: 'inprogress' })} />);
    const menu = open();

    expect(within(menu).queryByText('actionsMenu.moveTo')).not.toBeNull();
    expect(itemNames(menu).slice(-4)).toEqual([
      'To Do',
      'In Review',
      'Done',
      'Cancelled',
    ]);
  });

  it('moves the task to the top of the chosen column', () => {
    render(
      <ActionsDropdown task={makeTask({ id: 't9', status: 'inreview' })} />
    );
    const menu = open();

    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Done' }));

    expect(reorder).toHaveBeenCalledTimes(1);
    expect(reorder).toHaveBeenCalledWith('t9', {
      status: 'done',
      above_task_id: null,
      below_task_id: null,
    });
  });

  it('does not open the card the menu sits on', () => {
    const onCardClick = vi.fn();
    render(
      <div onClick={onCardClick}>
        <ActionsDropdown task={makeTask({ status: 'todo' })} />
      </div>
    );

    fireEvent.click(trigger());
    const menu = open();
    fireEvent.click(within(menu).getByRole('menuitem', { name: 'Done' }));

    expect(onCardClick).not.toHaveBeenCalled();
  });

  it('survives the move failing', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {});
    reorder.mockRejectedValue(new Error('offline'));
    render(<ActionsDropdown task={makeTask({ status: 'todo' })} />);

    fireEvent.click(within(open()).getByRole('menuitem', { name: 'Done' }));

    await vi.waitFor(() => expect(logged).toHaveBeenCalled());
    expect(logged.mock.calls[0][0]).toContain('Failed to move task');
  });

  it('offers no moves without a task', () => {
    render(<ActionsDropdown attempt={attempt} />);
    const menu = open();

    expect(within(menu).queryByText('actionsMenu.moveTo')).toBeNull();
    expect(within(menu).queryByRole('menuitem', { name: 'Done' })).toBeNull();
  });
});

describe('ActionsDropdown layout', () => {
  it('keeps the existing task actions ahead of the moves', () => {
    render(<ActionsDropdown task={makeTask({ status: 'todo' })} />);
    expect(itemNames(open()).slice(0, 3)).toEqual([
      'common:buttons.edit',
      'actionsMenu.duplicate',
      'common:buttons.delete',
    ]);
  });

  it('still opens the edit form from the menu', () => {
    const task = makeTask({ status: 'todo' });
    render(<ActionsDropdown task={task} />);

    fireEvent.click(
      within(open()).getByRole('menuitem', { name: 'common:buttons.edit' })
    );

    expect(openTaskForm).toHaveBeenCalledWith({
      mode: 'edit',
      projectId: 'project-1',
      task,
    });
  });

  it('puts leading items first, above attempt and task actions', () => {
    const onLeading = vi.fn();
    render(
      <ActionsDropdown
        task={makeTask({ status: 'todo' })}
        attempt={attempt}
        leadingItems={
          <DropdownMenuItem onClick={onLeading}>Collapse all</DropdownMenuItem>
        }
      />
    );
    const menu = open();

    expect(itemNames(menu)[0]).toBe('Collapse all');
    expect(itemNames(menu)).toContain('actionsMenu.openInIde');

    fireEvent.click(
      within(menu).getByRole('menuitem', { name: 'Collapse all' })
    );
    expect(onLeading).toHaveBeenCalledTimes(1);
  });

  it('leaves out "open in IDE" when the user does not use an editor', () => {
    editor.enabled = false;
    render(<ActionsDropdown task={makeTask()} attempt={attempt} />);
    const menu = open();

    expect(itemNames(menu)).not.toContain('actionsMenu.openInIde');
    expect(itemNames(menu)).toContain('actionsMenu.viewProcesses');
  });

  it('applies the trigger class it is given', () => {
    render(<ActionsDropdown task={makeTask()} triggerClassName="h-11 w-11" />);
    expect(trigger().className).toContain('h-11');
    expect(trigger().className).toContain('w-11');
    // The default icon height gives way to the larger target.
    expect(trigger().className.split(' ')).not.toContain('h-4');
  });
});

describe('ActionsDropdown actions', () => {
  const click = (name: string) =>
    fireEvent.click(within(open()).getByRole('menuitem', { name }));

  it('duplicates and deletes the task', async () => {
    const task = makeTask({ id: 't1' });
    vi.mocked(DeleteTaskConfirmationDialog.show).mockRejectedValue(
      new Error('cancelled')
    );
    render(<ActionsDropdown task={task} />);

    click('actionsMenu.duplicate');
    expect(openTaskForm).toHaveBeenCalledWith({
      mode: 'duplicate',
      projectId: 'project-1',
      initialTask: task,
    });

    // Cancelling the confirmation is not an error.
    click('common:buttons.delete');
    expect(DeleteTaskConfirmationDialog.show).toHaveBeenCalledWith({
      task,
      projectId: 'project-1',
    });
  });

  it('opens the attempt in the editor', () => {
    render(<ActionsDropdown attempt={attempt} />);
    expect(openInEditorFor).toHaveBeenLastCalledWith('attempt-1');
    click('actionsMenu.openInIde');
    expect(openInEditor).toHaveBeenCalledTimes(1);
  });

  it('opens the quick-open file dialog for the attempt', () => {
    render(<ActionsDropdown attempt={attempt} />);
    click('actionsMenu.openFile');
    expect(OpenFileDialog.show).toHaveBeenCalledWith({
      attemptId: 'attempt-1',
    });
  });

  it('opens the attempt dialogs with the attempt they are for', () => {
    const task = makeTask({ id: 't1' });
    render(<ActionsDropdown task={task} attempt={attempt} />);

    click('actionsMenu.viewProcesses');
    expect(ViewProcessesDialog.show).toHaveBeenCalledWith({
      sessionId: 'session-1',
    });

    click('actionsMenu.createNewAttempt');
    expect(CreateAttemptDialog.show).toHaveBeenCalledWith({ taskId: 't1' });

    click('actionsMenu.gitActions');
    expect(GitActionsDialog.show).toHaveBeenCalledWith({
      attemptId: 'attempt-1',
      task,
    });

    click('actionsMenu.editBranchName');
    expect(EditBranchNameDialog.show).toHaveBeenCalledWith({
      attemptId: 'attempt-1',
      currentBranchName: 'lr/1234-fix',
    });
  });

  it('creates a subtask based on the attempt branch', () => {
    render(<ActionsDropdown attempt={attempt} />);
    click('actionsMenu.createSubtask');
    expect(openTaskForm).toHaveBeenCalledWith({
      mode: 'subtask',
      projectId: 'project-1',
      parentTaskAttemptId: 'attempt-1',
      initialBaseBranch: 'lr/1234-fix',
    });
  });

  it('git actions need a task as well as an attempt', () => {
    render(<ActionsDropdown attempt={attempt} />);
    const item = within(open()).getByRole('menuitem', {
      name: 'actionsMenu.gitActions',
    });
    expect(item.getAttribute('aria-disabled')).toBe('true');
  });

  it('shows related tasks for the attempt', () => {
    render(<ActionsDropdown attempt={attempt} />);
    click('actionsMenu.viewRelatedTasks');
    expect(ViewRelatedTasksDialog.show).toHaveBeenCalledWith(
      expect.objectContaining({
        attemptId: 'attempt-1',
        projectId: 'project-1',
        attempt,
      })
    );
  });

  it('navigates to a related task in the classic UI', () => {
    render(<ActionsDropdown attempt={attempt} />);
    click('actionsMenu.viewRelatedTasks');
    const { onNavigateToTask } = vi.mocked(ViewRelatedTasksDialog.show).mock
      .calls[0][0] as { onNavigateToTask: (taskId: string) => void };
    onNavigateToTask('t2');
    expect(navigate).toHaveBeenCalledWith(
      '/local-projects/project-1/tasks/t2/attempts/latest'
    );
  });
});
