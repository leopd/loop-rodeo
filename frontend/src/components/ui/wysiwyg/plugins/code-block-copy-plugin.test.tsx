import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  act,
  cleanup,
  fireEvent,
  render,
  waitFor,
} from '@testing-library/react';

const writeClipboard = vi.fn<(text: string) => Promise<boolean>>(
  async () => true
);
vi.mock('@/vscode/bridge', () => ({
  writeClipboardViaBridge: (text: string) => writeClipboard(text),
}));

import WYSIWYGEditor from '@/components/ui/wysiwyg';

afterEach(() => {
  cleanup();
  writeClipboard.mockClear();
});

const MESSAGE = [
  'Here is the first command:',
  '',
  '```bash',
  'echo one',
  'echo two',
  '```',
  '',
  'And a second one:',
  '',
  '```bash',
  'ls -la',
  '```',
].join('\n');

async function renderMessage() {
  const result = render(<WYSIWYGEditor value={MESSAGE} disabled />);
  await waitFor(() =>
    expect(result.container.querySelectorAll('code').length).toBe(2)
  );
  return result;
}

describe('CodeBlockCopyPlugin', () => {
  it('copies only the hovered code block, not the whole message', async () => {
    const { container, findByRole } = await renderMessage();
    const [, second] = Array.from(container.querySelectorAll('code'));

    fireEvent.mouseMove(second);
    const button = await findByRole('button', { name: 'Copy code' });
    await act(async () => {
      fireEvent.click(button);
    });

    expect(writeClipboard).toHaveBeenCalledTimes(1);
    expect(writeClipboard).toHaveBeenCalledWith('ls -la');
  });

  it('preserves newlines in multi-line blocks', async () => {
    const { container, findByRole } = await renderMessage();
    const [first] = Array.from(container.querySelectorAll('code'));

    fireEvent.mouseMove(first);
    await act(async () => {
      fireEvent.click(await findByRole('button', { name: 'Copy code' }));
    });

    expect(writeClipboard).toHaveBeenCalledWith('echo one\necho two');
  });

  it('shows no code copy button when hovering prose', async () => {
    const { container, queryByRole } = await renderMessage();
    const paragraph = container.querySelector('p')!;

    fireEvent.mouseMove(paragraph);

    expect(queryByRole('button', { name: 'Copy code' })).toBeNull();
  });

  it('keeps the whole-message copy button copying the full markdown', async () => {
    const { getByRole } = await renderMessage();

    await act(async () => {
      fireEvent.click(
        getByRole('button', { name: 'Copy message as Markdown' })
      );
    });

    expect(writeClipboard).toHaveBeenCalledWith(MESSAGE);
  });
});
