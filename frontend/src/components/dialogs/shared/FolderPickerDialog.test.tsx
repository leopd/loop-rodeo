import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DirectoryEntry, DirectoryListResponse } from 'shared/types';

const list = vi.hoisted(() => vi.fn());

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('@/lib/api', () => ({ fileSystemApi: { list } }));

import { FolderPickerDialog } from './FolderPickerDialog';

const dir = (path: string, is_git_repo = false): DirectoryEntry =>
  ({
    name: path.split('/').pop()!,
    path,
    is_directory: true,
    is_git_repo,
  }) as DirectoryEntry;
const file = (path: string): DirectoryEntry =>
  ({
    name: path.split('/').pop()!,
    path,
    is_directory: false,
    is_git_repo: false,
  }) as DirectoryEntry;

// A tiny file system: what `list(path)` returns for each path.
const tree: Record<string, DirectoryEntry[]> = {
  '/home/me': [
    dir('/home/me/code'),
    dir('/home/me/docs'),
    file('/home/me/a.txt'),
  ],
  '/home/me/code': [dir('/home/me/code/app', true)],
  '/home': [dir('/home/me')],
};

const show = async (props: { value?: string } = {}) => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<string | null>;
  await act(async () => {
    result = FolderPickerDialog.show(props);
  });
  await screen.findByText('code');
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

const pathInput = () =>
  screen.getByPlaceholderText('/path/to/your/project') as HTMLInputElement;
const button = (name: string) =>
  screen.getByRole('button', { name }) as HTMLButtonElement;
// Home and Up are icon-only buttons, in that order, before the path label.
const navButtons = () => {
  const go = button('folderPicker.go');
  const all = screen.getAllByRole('button') as HTMLButtonElement[];
  const after = all.slice(all.indexOf(go) + 1);
  return { home: after[0], up: after[1] };
};

beforeEach(() => {
  list.mockReset();
  list.mockImplementation(
    async (path?: string): Promise<DirectoryListResponse> => {
      const p = path ?? '/home/me';
      if (!(p in tree)) throw new Error(`No such directory: ${p}`);
      return { entries: tree[p], current_path: p };
    }
  );
});

afterEach(async () => {
  await act(async () => FolderPickerDialog.remove());
  cleanup();
});

describe('FolderPickerDialog', () => {
  it('opens on the home directory, keeping the given path', async () => {
    await show({ value: '/preset' });
    expect(list).toHaveBeenCalledWith(undefined);
    expect(screen.getByText('/home/me')).toBeTruthy();
    expect(pathInput().value).toBe('/preset');
  });

  it('navigates into folders, filling in the path; files are inert', async () => {
    const { result } = await show();
    fireEvent.click(screen.getByText('a.txt'));
    expect(list).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByText('code'));
    expect(await screen.findByText('app')).toBeTruthy();
    expect(list).toHaveBeenLastCalledWith('/home/me/code');
    expect(pathInput().value).toBe('/home/me/code');
    expect(screen.getByText('folderPicker.gitRepo')).toBeTruthy();

    fireEvent.click(button('folderPicker.selectPath'));
    expect(await result).toBe('/home/me/code');
  });

  it('filters the listing by name, case-insensitively', async () => {
    await show();
    fireEvent.change(
      screen.getByPlaceholderText('Filter folders and files...'),
      { target: { value: 'DOC' } }
    );
    expect(screen.getByText('docs')).toBeTruthy();
    expect(screen.queryByText('code')).toBeNull();

    fireEvent.change(
      screen.getByPlaceholderText('Filter folders and files...'),
      { target: { value: 'zzz' } }
    );
    expect(screen.getByText('No matches found')).toBeTruthy();
  });

  it('goes up to the parent and back home', async () => {
    await show();
    fireEvent.click(navButtons().up);
    expect(await screen.findByText('me')).toBeTruthy();
    expect(list).toHaveBeenLastCalledWith('/home');
    expect(pathInput().value).toBe('/home');

    fireEvent.click(navButtons().home);
    expect(await screen.findByText('code')).toBeTruthy();
    expect(list).toHaveBeenLastCalledWith(undefined);
  });

  it('goes to a typed path, and shows an error for a bad one', async () => {
    await show();
    fireEvent.change(pathInput(), { target: { value: '/home/me/code' } });
    fireEvent.click(button('folderPicker.go'));
    expect(await screen.findByText('app')).toBeTruthy();

    fireEvent.change(pathInput(), { target: { value: '/nope' } });
    fireEvent.click(button('folderPicker.go'));
    expect(await screen.findByText('No such directory: /nope')).toBeTruthy();
  });

  it('selects the typed path, trimmed only for the enabled check', async () => {
    const { result } = await show();
    fireEvent.change(pathInput(), { target: { value: '   ' } });
    expect(button('folderPicker.selectPath').disabled).toBe(true);
    fireEvent.change(pathInput(), { target: { value: '/typed/path' } });
    fireEvent.click(button('folderPicker.selectPath'));
    expect(await result).toBe('/typed/path');
  });

  it('"select current" returns the browsed folder when nothing is typed', async () => {
    const { result } = await show();
    expect(pathInput().value).toBe('');
    fireEvent.click(button('folderPicker.selectCurrent'));
    expect(await result).toBe('/home/me');
  });

  it('says so when a folder is empty', async () => {
    tree['/home/me/docs'] = [];
    await show();
    fireEvent.click(screen.getByText('docs'));
    expect(await screen.findByText('No folders found')).toBeTruthy();
    delete tree['/home/me/docs'];
  });

  it('cancel resolves null', async () => {
    const { result } = await show();
    fireEvent.click(button('buttons.cancel'));
    expect(await result).toBeNull();
  });

  it('disables "up" at the root', async () => {
    list.mockResolvedValue({ entries: [dir('/code')], current_path: '/' });
    await show();
    await waitFor(() => expect(navButtons().up.disabled).toBe(true));
  });
});
