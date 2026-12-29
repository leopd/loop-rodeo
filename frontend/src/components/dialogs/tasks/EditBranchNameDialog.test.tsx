import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { makeQueryClient } from '@/test/render';

const renameBranch = vi.hoisted(() => vi.fn());

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t: (key: string) => key }),
}));
// The real useRenameBranch runs; only the request is stubbed.
vi.mock('@/lib/api', () => ({ attemptsApi: { renameBranch } }));

import {
  EditBranchNameDialog,
  type EditBranchNameDialogResult,
} from './EditBranchNameDialog';

const show = async () => {
  render(
    <QueryClientProvider client={makeQueryClient()}>
      <NiceModal.Provider>
        <div />
      </NiceModal.Provider>
    </QueryClientProvider>
  );
  let result!: Promise<EditBranchNameDialogResult>;
  await act(async () => {
    result = EditBranchNameDialog.show({
      attemptId: 'a1',
      currentBranchName: 'lr/old',
    });
  });
  const input = (await screen.findByLabelText(
    'editBranchName.dialog.branchNameLabel'
  )) as HTMLInputElement;
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result, input };
};

const renameButton = () =>
  screen.getByRole('button', {
    name: 'editBranchName.dialog.action',
  }) as HTMLButtonElement;

beforeEach(() => {
  renameBranch.mockReset();
  renameBranch.mockImplementation(async (_id: string, branch: string) => ({
    branch,
  }));
});

afterEach(async () => {
  await act(async () => EditBranchNameDialog.remove());
  cleanup();
});

describe('EditBranchNameDialog', () => {
  it('starts with the current name and renames to the trimmed new one', async () => {
    const { result, input } = await show();
    expect(input.value).toBe('lr/old');
    fireEvent.change(input, { target: { value: '  lr/new  ' } });
    fireEvent.click(renameButton());

    expect(await result).toEqual({ action: 'confirmed', branchName: 'lr/new' });
    expect(renameBranch).toHaveBeenCalledWith('a1', 'lr/new');
  });

  it('Enter in the field renames too', async () => {
    const { result, input } = await show();
    fireEvent.change(input, { target: { value: 'lr/enter' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(await result).toMatchObject({ branchName: 'lr/enter' });
  });

  it('treats an unchanged name as a cancel, without a request', async () => {
    const { result, input } = await show();
    fireEvent.change(input, { target: { value: ' lr/old ' } });
    fireEvent.click(renameButton());
    expect(await result).toEqual({ action: 'canceled' });
    expect(renameBranch).not.toHaveBeenCalled();
  });

  it('cannot rename to a blank name', async () => {
    const { input } = await show();
    fireEvent.change(input, { target: { value: '   ' } });
    expect(renameButton().disabled).toBe(true);
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(screen.getByText('Branch name cannot be empty')).toBeTruthy();
    expect(renameBranch).not.toHaveBeenCalled();
  });

  it('rejects spaces, and clears the error on the next edit', async () => {
    const { input } = await show();
    fireEvent.change(input, { target: { value: 'my branch' } });
    fireEvent.click(renameButton());
    expect(screen.getByText('Branch name cannot contain spaces')).toBeTruthy();
    expect(renameBranch).not.toHaveBeenCalled();

    fireEvent.change(input, { target: { value: 'my-branch' } });
    expect(screen.queryByText('Branch name cannot contain spaces')).toBeNull();
  });

  it('shows the server error and stays open', async () => {
    renameBranch.mockRejectedValue(new Error('branch already exists'));
    const { input } = await show();
    fireEvent.change(input, { target: { value: 'lr/taken' } });
    fireEvent.click(renameButton());
    expect(await screen.findByText('branch already exists')).toBeTruthy();
    expect(renameButton().disabled).toBe(false);
  });

  it('disables the form while renaming', async () => {
    renameBranch.mockReturnValue(new Promise(() => {}));
    const { input } = await show();
    fireEvent.change(input, { target: { value: 'lr/slow' } });
    fireEvent.click(renameButton());
    const busy = (await screen.findByRole('button', {
      name: 'editBranchName.dialog.renaming',
    })) as HTMLButtonElement;
    expect(busy.disabled).toBe(true);
    expect(input.disabled).toBe(true);
  });

  it('Cancel resolves canceled', async () => {
    const { result } = await show();
    fireEvent.click(
      screen.getByRole('button', { name: 'common:buttons.cancel' })
    );
    expect(await result).toEqual({ action: 'canceled' });
  });
});
