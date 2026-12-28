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

const forcePush = vi.hoisted(() => vi.fn());

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({
    t: (key: string, opts?: { branchLabel?: string }) =>
      opts?.branchLabel !== undefined ? `${key}:[${opts.branchLabel}]` : key,
  }),
}));
vi.mock('@/lib/api', () => ({ attemptsApi: { forcePush } }));

import { ForcePushDialog } from './ForcePushDialog';

const show = async (branchName?: string) => {
  render(
    <QueryClientProvider client={makeQueryClient()}>
      <NiceModal.Provider>
        <div />
      </NiceModal.Provider>
    </QueryClientProvider>
  );
  let result!: Promise<string>;
  await act(async () => {
    result = ForcePushDialog.show({
      attemptId: 'a1',
      repoId: 'r1',
      branchName,
    });
  });
  await screen.findByText('tasks:git.forcePushDialog.title');
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

const pushButton = () =>
  screen.getByRole('button', {
    name: /tasks:git\.states\.forcePush/,
  }) as HTMLButtonElement;

beforeEach(() => {
  forcePush.mockReset();
  vi.spyOn(console, 'error').mockImplementation(() => {});
});

afterEach(async () => {
  await act(async () => ForcePushDialog.remove());
  cleanup();
});

describe('ForcePushDialog', () => {
  it('force-pushes the repo and resolves success', async () => {
    forcePush.mockResolvedValue({ success: true });
    const { result } = await show('feature/x');
    expect(
      screen.getByText('tasks:git.forcePushDialog.description:[ "feature/x"]')
    ).toBeTruthy();
    fireEvent.click(pushButton());
    expect(await result).toBe('success');
    expect(forcePush).toHaveBeenCalledWith('a1', { repo_id: 'r1' });
  });

  it('leaves the branch out of the text when it is not known', async () => {
    await show();
    expect(
      screen.getByText('tasks:git.forcePushDialog.description:[]')
    ).toBeTruthy();
  });

  it('disables both buttons while pushing', async () => {
    forcePush.mockReturnValue(new Promise(() => {}));
    await show();
    fireEvent.click(pushButton());
    const pushing = await screen.findByRole('button', {
      name: 'tasks:git.states.forcePushing',
    });
    expect((pushing as HTMLButtonElement).disabled).toBe(true);
    expect(
      (
        screen.getByRole('button', {
          name: 'common:buttons.cancel',
        }) as HTMLButtonElement
      ).disabled
    ).toBe(true);
  });

  it('shows the push error and stays open for a retry', async () => {
    forcePush.mockResolvedValueOnce({
      success: false,
      message: 'remote rejected',
    });
    forcePush.mockResolvedValueOnce({ success: true });
    const { result } = await show();
    fireEvent.click(pushButton());
    expect(await screen.findByText('remote rejected')).toBeTruthy();

    fireEvent.click(pushButton());
    expect(await result).toBe('success');
    expect(forcePush).toHaveBeenCalledTimes(2);
  });

  it('falls back to a generic message when the request throws without one', async () => {
    forcePush.mockRejectedValue('network down');
    await show();
    fireEvent.click(pushButton());
    expect(
      await screen.findByText('tasks:git.forcePushDialog.error')
    ).toBeTruthy();
  });

  it('cancel resolves canceled without pushing', async () => {
    const { result } = await show();
    fireEvent.click(
      screen.getByRole('button', { name: 'common:buttons.cancel' })
    );
    expect(await result).toBe('canceled');
    expect(forcePush).not.toHaveBeenCalled();
  });
});
