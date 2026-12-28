import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('@/components/tasks/BranchSelector', () => ({
  default: ({ onBranchSelect }: { onBranchSelect: (b: string) => void }) => (
    <button onClick={() => onBranchSelect('dev')}>pick dev</button>
  ),
}));

import {
  ChangeTargetBranchDialog,
  type ChangeTargetBranchDialogResult,
} from './ChangeTargetBranchDialog';

const show = async (offerRebase?: boolean) => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<ChangeTargetBranchDialogResult>;
  await act(async () => {
    result = ChangeTargetBranchDialog.show({ branches: [], offerRebase });
  });
  fireEvent.click(await screen.findByText('pick dev'));
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

const confirm = () =>
  fireEvent.click(
    screen.getByRole('button', { name: 'branches.changeTarget.dialog.action' })
  );
const rebaseBox = () =>
  screen.queryByRole('checkbox', {
    name: 'branches.changeTarget.dialog.rebaseNow',
  });

afterEach(async () => {
  await act(async () => ChangeTargetBranchDialog.remove());
  cleanup();
});

describe('ChangeTargetBranchDialog', () => {
  it('rebases onto the new branch only when asked to', async () => {
    const { result } = await show(true);
    fireEvent.click(rebaseBox()!);
    confirm();
    expect(await result).toEqual({
      action: 'confirmed',
      branchName: 'dev',
      rebase: true,
    });
  });

  it('leaves the rebase off by default', async () => {
    const { result } = await show(true);
    confirm();
    expect(await result).toMatchObject({ branchName: 'dev', rebase: false });
  });

  it('has no rebase option when one could not run', async () => {
    const { result } = await show();
    expect(rebaseBox()).toBeNull();
    confirm();
    expect(await result).toMatchObject({ rebase: false });
  });
});
