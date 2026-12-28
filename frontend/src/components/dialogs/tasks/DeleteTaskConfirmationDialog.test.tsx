import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { makeTask } from '@/test/fixtures';

const deleteTask = vi.hoisted(() => vi.fn());
vi.mock('@/lib/api', () => ({ tasksApi: { delete: deleteTask } }));

import { DeleteTaskConfirmationDialog } from './DeleteTaskConfirmationDialog';

const show = async () => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<void>;
  await act(async () => {
    result = DeleteTaskConfirmationDialog.show({
      task: makeTask({ id: 't7', title: 'Fix login' }),
      projectId: 'p1',
    });
  });
  // Swallow so a rejection asserted later isn't reported as unhandled first.
  result.catch(() => {});
  await screen.findByText('Delete Task', { selector: 'h3' });
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

const deleteButton = () =>
  screen.getByRole('button', { name: 'Delete Task' }) as HTMLButtonElement;

beforeEach(() => {
  deleteTask.mockReset();
  deleteTask.mockResolvedValue(undefined);
});

afterEach(async () => {
  await act(async () => DeleteTaskConfirmationDialog.remove());
  cleanup();
});

describe('DeleteTaskConfirmationDialog', () => {
  it('names the task and deletes it on confirm', async () => {
    const { result } = await show();
    expect(screen.getByText('"Fix login"')).toBeTruthy();
    fireEvent.click(deleteButton());
    await expect(result).resolves.toBeUndefined();
    expect(deleteTask).toHaveBeenCalledWith('t7');
  });

  it('shows the error and stays open when deletion fails', async () => {
    deleteTask.mockRejectedValue(new Error('task has running attempts'));
    await show();
    fireEvent.click(deleteButton());
    expect(await screen.findByText('task has running attempts')).toBeTruthy();
    expect(deleteButton().disabled).toBe(false);
  });

  it('disables both buttons while deleting', async () => {
    deleteTask.mockReturnValue(new Promise(() => {}));
    await show();
    fireEvent.click(deleteButton());
    const busy = (await screen.findByRole('button', {
      name: 'Deleting...',
    })) as HTMLButtonElement;
    expect(busy.disabled).toBe(true);
    expect(
      (screen.getByRole('button', { name: 'Cancel' }) as HTMLButtonElement)
        .disabled
    ).toBe(true);
  });

  it('Cancel rejects without deleting', async () => {
    const { result } = await show();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await expect(result).rejects.toBeUndefined();
    expect(deleteTask).not.toHaveBeenCalled();
  });
});
