import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BaseCodingAgent } from 'shared/types';

vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({
    profiles: { [BaseCodingAgent.CLAUDE_CODE]: {} },
    config: null,
  }),
}));
// Each of these asks the server whether a binary is on PATH.
const editorAvailability = vi.hoisted(() => vi.fn(() => null));
vi.mock('@/hooks/useEditorAvailability', () => ({
  useEditorAvailability: editorAvailability,
}));
vi.mock('@/hooks/useAgentAvailability', () => ({
  useAgentAvailability: () => null,
}));

import { OnboardingDialog, type OnboardingResult } from './OnboardingDialog';

const show = async () => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<OnboardingResult>;
  await act(async () => {
    result = OnboardingDialog.show();
  });
  await screen.findByText('Still using an IDE?');
  // Wrapped: an async function returning the promise would wait for it.
  return { result };
};

const answer = (name: 'Yes' | 'No') =>
  fireEvent.click(screen.getByRole('button', { name }));
const continueButton = () =>
  screen.getByRole('button', { name: 'Continue' }) as HTMLButtonElement;
const editorPicker = () => screen.queryByLabelText('Preferred Editor');

afterEach(async () => {
  await act(async () => OnboardingDialog.remove());
  cleanup();
  editorAvailability.mockClear();
});

describe('OnboardingDialog', () => {
  it('asks about an IDE, warns about bugs, and waits for an answer', async () => {
    await show();

    expect(screen.getByText(/may be\s+accumulating bugs/)).not.toBeNull();
    expect(editorPicker()).toBeNull();
    expect(continueButton().disabled).toBe(true);
    // No point checking whether an editor is installed before they say yes.
    expect(editorAvailability).not.toHaveBeenCalledWith('VS_CODE');
  });

  it('turns the editor off when the answer is No', async () => {
    const { result } = await show();

    answer('No');
    expect(editorPicker()).toBeNull();
    expect(continueButton().disabled).toBe(false);
    await act(async () => fireEvent.click(continueButton()));

    await expect(result).resolves.toMatchObject({ useEditor: false });
  });

  it('shows the editor picker and keeps the chosen editor on Yes', async () => {
    const { result } = await show();

    answer('Yes');
    const picker = editorPicker() as HTMLSelectElement;
    expect(picker).not.toBeNull();
    fireEvent.change(picker, { target: { value: 'CURSOR' } });
    await act(async () => fireEvent.click(continueButton()));

    await expect(result).resolves.toMatchObject({
      useEditor: true,
      editor: { editor_type: 'CURSOR' },
    });
  });

  it('needs a command before continuing with a custom editor', async () => {
    await show();

    answer('Yes');
    fireEvent.change(editorPicker()!, { target: { value: 'CUSTOM' } });
    expect(continueButton().disabled).toBe(true);
    fireEvent.change(screen.getByLabelText('Custom Command'), {
      target: { value: 'nvim' },
    });
    expect(continueButton().disabled).toBe(false);
  });
});
