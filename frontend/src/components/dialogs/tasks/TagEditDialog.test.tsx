import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Tag } from 'shared/types';

const api = vi.hoisted(() => ({ create: vi.fn(), update: vi.fn() }));

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('@/lib/api', () => ({ tagsApi: api }));

import { TagEditDialog, type TagEditResult } from './TagEditDialog';

const K = 'settings.general.tags.dialog.';
const existing = {
  id: 'tag-1',
  tag_name: 'review',
  content: 'Please review',
} as Tag;

const show = async (tag: Tag | null = null) => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<TagEditResult>;
  await act(async () => {
    result = TagEditDialog.show({ tag });
  });
  const name = (await screen.findByPlaceholderText(
    `${K}tagName.placeholder`
  )) as HTMLInputElement;
  const content = screen.getByPlaceholderText(
    `${K}content.placeholder`
  ) as HTMLTextAreaElement;
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result, name, content };
};

const button = (key: string) =>
  screen.getByRole('button', {
    name: `${K}buttons.${key}`,
  }) as HTMLButtonElement;

beforeEach(() => {
  api.create.mockReset().mockResolvedValue({});
  api.update.mockReset().mockResolvedValue({});
});

afterEach(async () => {
  await act(async () => TagEditDialog.remove());
  cleanup();
});

describe('TagEditDialog', () => {
  it('creates a tag from the name and content', async () => {
    const { result, name, content } = await show();
    expect(screen.getByText(`${K}createTitle`)).toBeTruthy();
    expect(button('create').disabled).toBe(true);

    fireEvent.change(name, { target: { value: 'bug' } });
    fireEvent.change(content, { target: { value: 'Steps to reproduce' } });
    expect(button('create').disabled).toBe(false);
    fireEvent.click(button('create'));

    expect(await result).toBe('saved');
    expect(api.create).toHaveBeenCalledWith({
      tag_name: 'bug',
      content: 'Steps to reproduce',
    });
  });

  it('needs content before it can save', async () => {
    const { name, content } = await show();
    fireEvent.change(name, { target: { value: 'bug' } });
    fireEvent.change(content, { target: { value: '   ' } });
    expect(button('create').disabled).toBe(true);
  });

  it('needs a name', async () => {
    const { content } = await show();
    fireEvent.change(content, { target: { value: 'text' } });
    fireEvent.click(button('create'));
    expect(screen.getByText(`${K}errors.nameRequired`)).toBeTruthy();
    expect(api.create).not.toHaveBeenCalled();
  });

  it('rejects a name with spaces as it is typed', async () => {
    const { name, content } = await show();
    fireEvent.change(content, { target: { value: 'text' } });
    fireEvent.change(name, { target: { value: 'my tag' } });
    expect(screen.getByText(`${K}tagName.error`)).toBeTruthy();
    expect(name.getAttribute('aria-invalid')).toBe('true');
    expect(button('create').disabled).toBe(true);

    fireEvent.change(name, { target: { value: 'my_tag' } });
    expect(screen.queryByText(`${K}tagName.error`)).toBeNull();
    expect(button('create').disabled).toBe(false);
  });

  it('edits an existing tag', async () => {
    const { result, name, content } = await show(existing);
    expect(screen.getByText(`${K}editTitle`)).toBeTruthy();
    expect(name.value).toBe('review');
    expect(content.value).toBe('Please review');

    fireEvent.change(name, { target: { value: 'reviewed' } });
    fireEvent.click(button('update'));
    expect(await result).toBe('saved');
    expect(api.update).toHaveBeenCalledWith('tag-1', {
      tag_name: 'reviewed',
      content: 'Please review',
    });
    expect(api.create).not.toHaveBeenCalled();
  });

  it('shows a save error and stays open', async () => {
    api.update.mockRejectedValue(new Error('name taken'));
    await show(existing);
    fireEvent.click(button('update'));
    expect(await screen.findByText('name taken')).toBeTruthy();
    expect(button('update').disabled).toBe(false);
  });

  it('Cancel resolves canceled without saving', async () => {
    const { result } = await show(existing);
    fireEvent.click(button('cancel'));
    expect(await result).toBe('canceled');
    expect(api.update).not.toHaveBeenCalled();
  });
});
