import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));

import {
  CreateConfigurationDialog,
  type CreateConfigurationResult,
} from './CreateConfigurationDialog';

const show = async (existingConfigs = ['DEFAULT', 'PLAN']) => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<CreateConfigurationResult>;
  await act(async () => {
    result = CreateConfigurationDialog.show({
      executorType: 'CLAUDE_CODE',
      existingConfigs,
    });
  });
  await screen.findByText('Create New Configuration');
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

const nameInput = () =>
  screen.getByLabelText('Configuration Name') as HTMLInputElement;
const typeName = (value: string) =>
  fireEvent.change(nameInput(), { target: { value } });
const createButton = () =>
  screen.getByRole('button', {
    name: 'Create Configuration',
  }) as HTMLButtonElement;

afterEach(async () => {
  await act(async () => CreateConfigurationDialog.remove());
  cleanup();
});

describe('CreateConfigurationDialog', () => {
  it('creates a blank configuration with the trimmed name', async () => {
    const { result } = await show();
    expect(createButton().disabled).toBe(true);
    typeName('  FAST_mode-2 ');
    fireEvent.click(createButton());
    expect(await result).toEqual({
      action: 'created',
      configName: 'FAST_mode-2',
      cloneFrom: null,
    });
  });

  it('can clone an existing configuration, or go back to blank', async () => {
    const { result } = await show();
    const clone = screen.getByLabelText(
      'Clone from (optional)'
    ) as HTMLSelectElement;
    expect(clone.value).toBe('__blank__');
    expect(
      Array.from(clone.options)
        .map((o) => o.textContent)
        .filter(Boolean)
    ).toEqual(['Start blank', 'Clone from DEFAULT', 'Clone from PLAN']);

    fireEvent.change(clone, { target: { value: 'DEFAULT' } });
    fireEvent.change(clone, { target: { value: '__blank__' } });
    fireEvent.change(clone, { target: { value: 'PLAN' } });
    typeName('COPY');
    fireEvent.click(createButton());
    expect(await result).toEqual({
      action: 'created',
      configName: 'COPY',
      cloneFrom: 'PLAN',
    });
  });

  it.each([
    ['has spaces', 'my config', 'can only contain letters'],
    ['has punctuation', 'a.b', 'can only contain letters'],
    ['already exists', ' PLAN ', 'already exists'],
  ])('rejects a name that %s', async (_why, name, message) => {
    await show();
    typeName(name);
    fireEvent.click(createButton());
    expect(screen.getByText(new RegExp(message))).toBeTruthy();
    // Still open; editing clears the error.
    typeName('OK');
    expect(screen.queryByText(new RegExp(message))).toBeNull();
  });

  it('caps names at 40 characters', async () => {
    await show();
    expect(nameInput().maxLength).toBe(40);
    // maxLength only limits typing; a longer value is still validated.
    typeName('x'.repeat(41));
    fireEvent.click(createButton());
    expect(screen.getByText(/40 characters or less/)).toBeTruthy();
  });

  it('cancel resolves canceled', async () => {
    const { result } = await show();
    typeName('NEW');
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(await result).toEqual({ action: 'canceled' });
  });
});
