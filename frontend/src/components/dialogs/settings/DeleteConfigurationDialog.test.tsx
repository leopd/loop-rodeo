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
  useTranslation: () => ({
    t: (key: string, opts?: { configName?: string; executorType?: string }) =>
      opts?.configName ? `${key}:${opts.executorType}/${opts.configName}` : key,
  }),
}));

import {
  DeleteConfigurationDialog,
  type DeleteConfigurationResult,
} from './DeleteConfigurationDialog';

const show = async () => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<DeleteConfigurationResult>;
  await act(async () => {
    result = DeleteConfigurationDialog.show({
      configName: 'PLAN',
      executorType: 'CLAUDE_CODE',
    });
  });
  await screen.findByText('settings:settings.agents.deleteConfigDialog.title');
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

afterEach(async () => {
  await act(async () => DeleteConfigurationDialog.remove());
  cleanup();
});

describe('DeleteConfigurationDialog', () => {
  it('names the configuration and confirms deletion', async () => {
    const { result } = await show();
    expect(
      screen.getByText(
        'settings:settings.agents.deleteConfigDialog.description:CLAUDE_CODE/PLAN'
      )
    ).toBeTruthy();
    fireEvent.click(
      screen.getByRole('button', { name: 'common:buttons.delete' })
    );
    expect(await result).toBe('deleted');
  });

  it('cancel resolves canceled', async () => {
    const { result } = await show();
    fireEvent.click(
      screen.getByRole('button', { name: 'common:buttons.cancel' })
    );
    expect(await result).toBe('canceled');
  });
});
