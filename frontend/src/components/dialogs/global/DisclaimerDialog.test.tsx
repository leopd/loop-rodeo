import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, describe, expect, it } from 'vitest';
import { DisclaimerDialog } from './DisclaimerDialog';

afterEach(async () => {
  await act(async () => DisclaimerDialog.remove());
  cleanup();
});

describe('DisclaimerDialog', () => {
  it('can only be left by accepting it', async () => {
    render(
      <NiceModal.Provider>
        <div />
      </NiceModal.Provider>
    );
    let result!: Promise<'accepted' | void>;
    await act(async () => {
      result = DisclaimerDialog.show();
    });
    await screen.findByText('Safety Notice');
    expect(screen.queryByRole('button', { name: 'Close' })).toBeNull();

    fireEvent.click(
      screen.getByRole('button', { name: 'I Understand, Continue' })
    );
    expect(await result).toBe('accepted');
  });
});
