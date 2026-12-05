import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

const writeClipboard = vi.hoisted(() =>
  vi.fn<(text: string) => Promise<boolean>>(async () => true)
);

vi.mock('@/vscode/bridge', () => ({
  writeClipboardViaBridge: (text: string) => writeClipboard(text),
}));

import { CopyBranchNameButton } from './CopyBranchNameButton';

const copyButton = () =>
  screen.getByRole('button', { name: 'attempt.copyBranch' });

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

beforeEach(() => {
  writeClipboard.mockReset();
  writeClipboard.mockResolvedValue(true);
});

describe('CopyBranchNameButton', () => {
  it('copies the branch name when clicked', async () => {
    render(<CopyBranchNameButton branch="feature/copy-branch" />);

    fireEvent.click(copyButton());

    expect(writeClipboard).toHaveBeenCalledWith('feature/copy-branch');
    expect(
      await screen.findByRole('button', { name: 'attempt.copied' })
    ).toBeTruthy();
  });

  it('clears the copied state after two seconds', async () => {
    vi.useFakeTimers();
    render(<CopyBranchNameButton branch="feature/copy-branch" />);

    fireEvent.click(copyButton());
    await act(async () => {
      await Promise.resolve();
    });

    expect(screen.getByRole('button', { name: 'attempt.copied' })).toBeTruthy();

    act(() => {
      vi.advanceTimersByTime(2000);
    });

    expect(copyButton()).toBeTruthy();
  });

  it('does not mark copied when the clipboard write fails', async () => {
    writeClipboard.mockRejectedValue(new Error('denied'));
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    render(<CopyBranchNameButton branch="feature/copy-branch" />);

    fireEvent.click(copyButton());

    await act(async () => {
      await Promise.resolve();
    });

    expect(screen.queryByRole('button', { name: 'attempt.copied' })).toBeNull();
    expect(warn).toHaveBeenCalled();
    warn.mockRestore();
  });
});
