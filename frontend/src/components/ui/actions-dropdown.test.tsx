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
vi.mock('react-router-dom', () => ({ useNavigate: () => vi.fn() }));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'project-1' }),
}));
vi.mock('@/hooks/useOpenInEditor', () => ({ useOpenInEditor: () => vi.fn() }));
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

import { ActionsDropdown } from './actions-dropdown';
import { DropdownMenuItem } from './dropdown-menu';

const attempt = {
  id: 'attempt-1',
  branch: 'vk/1234-fix',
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
