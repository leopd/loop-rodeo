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
import type { DirectoryEntry, Repo } from 'shared/types';

const api = vi.hoisted(() => ({
  listGitRepos: vi.fn(),
  register: vi.fn(),
  init: vi.fn(),
  pickFolder: vi.fn(),
}));

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({
    t: (key: string, opts?: { seconds?: number }) =>
      opts?.seconds !== undefined ? `${key}:${opts.seconds}` : key,
  }),
}));
vi.mock('@/lib/api', () => ({
  fileSystemApi: { listGitRepos: api.listGitRepos },
  repoApi: { register: api.register, init: api.init },
}));
vi.mock('./FolderPickerDialog', () => ({
  FolderPickerDialog: { show: api.pickFolder },
}));

import { RepoPickerDialog } from './RepoPickerDialog';

const entry = (name: string): DirectoryEntry =>
  ({
    name,
    path: `/code/${name}`,
    is_directory: true,
    is_git_repo: true,
  }) as DirectoryEntry;
const repo = { id: 'repo-1', path: '/code/a' } as Repo;

const show = async () => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<Repo | null>;
  await act(async () => {
    result = RepoPickerDialog.show({});
  });
  await screen.findByText('From Git Repository');
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

const button = (name: string) =>
  screen.getByRole('button', { name }) as HTMLButtonElement;

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.listGitRepos.mockResolvedValue([]);
  api.register.mockResolvedValue(repo);
  api.init.mockResolvedValue(repo);
});

afterEach(async () => {
  vi.useRealTimers();
  await act(async () => RepoPickerDialog.remove());
  cleanup();
});

describe('RepoPickerDialog: existing repository', () => {
  it('lists found repos and registers the one picked', async () => {
    api.listGitRepos.mockResolvedValue([entry('a'), entry('b')]);
    const { result } = await show();
    fireEvent.click(screen.getByText('From Git Repository'));
    fireEvent.click(await screen.findByText('b'));

    expect(await result).toBe(repo);
    expect(api.register).toHaveBeenCalledWith({ path: '/code/b' });
  });

  it('shows three repos at first and the rest on request', async () => {
    api.listGitRepos.mockResolvedValue(
      ['a', 'b', 'c', 'd', 'e'].map((n) => entry(n))
    );
    await show();
    fireEvent.click(screen.getByText('From Git Repository'));
    await screen.findByText('a');
    expect(screen.queryByText('d')).toBeNull();

    fireEvent.click(button('Show 2 more repositories'));
    expect(screen.getByText('e')).toBeTruthy();
    fireEvent.click(button('Show less'));
    expect(screen.queryByText('e')).toBeNull();
  });

  it('says so when no repos are found', async () => {
    await show();
    fireEvent.click(screen.getByText('From Git Repository'));
    expect(await screen.findByText('repoSearch.noReposFound')).toBeTruthy();
    expect(api.listGitRepos).toHaveBeenCalledTimes(1);
  });

  it('shows an error when the search fails', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    api.listGitRepos.mockRejectedValue(new Error('boom'));
    await show();
    fireEvent.click(screen.getByText('From Git Repository'));
    expect(await screen.findByText('Failed to load repositories')).toBeTruthy();
    expect(screen.queryByText('repoSearch.noReposFound')).toBeNull();
  });

  it('shows a registration error and stays open', async () => {
    api.listGitRepos.mockResolvedValue([entry('a')]);
    api.register.mockRejectedValue(new Error('not a git repo'));
    await show();
    fireEvent.click(screen.getByText('From Git Repository'));
    fireEvent.click(await screen.findByText('a'));
    expect(await screen.findByText('not a git repo')).toBeTruthy();
  });

  it('tells the user when the search is slow', async () => {
    api.listGitRepos.mockReturnValue(new Promise(() => {}));
    await show();
    vi.useFakeTimers();
    fireEvent.click(screen.getByText('From Git Repository'));
    expect(screen.getByText('repoSearch.searching')).toBeTruthy();

    await act(async () => vi.advanceTimersByTime(2000));
    expect(screen.getByText('repoSearch.stillSearching:2')).toBeTruthy();
    expect(screen.queryByText('repoSearch.takingLonger')).toBeNull();
    await act(async () => vi.advanceTimersByTime(1000));
    expect(screen.getByText('repoSearch.takingLonger')).toBeTruthy();
  });

  it('registers a folder chosen by browsing', async () => {
    api.pickFolder.mockResolvedValue('/elsewhere/repo');
    const { result } = await show();
    fireEvent.click(screen.getByText('From Git Repository'));
    fireEvent.click(screen.getByText('Browse for repository'));
    expect(await result).toBe(repo);
    expect(api.register).toHaveBeenCalledWith({ path: '/elsewhere/repo' });
  });

  it('does nothing when browsing is cancelled', async () => {
    api.pickFolder.mockResolvedValue(null);
    await show();
    fireEvent.click(screen.getByText('From Git Repository'));
    fireEvent.click(screen.getByText('Browse for repository'));
    await waitFor(() => expect(api.pickFolder).toHaveBeenCalled());
    expect(api.register).not.toHaveBeenCalled();
    expect(screen.getByText('Browse for repository')).toBeTruthy();
  });
});

describe('RepoPickerDialog: new repository', () => {
  const openNew = async () => {
    const shown = await show();
    fireEvent.click(screen.getByText('Create New Repository'));
    return shown;
  };

  it('needs a name before it can create', async () => {
    await openNew();
    expect(button('Create Repository').disabled).toBe(true);
    fireEvent.change(screen.getByLabelText(/Repository Name/), {
      target: { value: '   ' },
    });
    expect(button('Create Repository').disabled).toBe(true);
  });

  it('creates in the current directory by default, trimming the name', async () => {
    const { result } = await openNew();
    fireEvent.change(screen.getByLabelText(/Repository Name/), {
      target: { value: ' my-app ' },
    });
    fireEvent.click(button('Create Repository'));
    expect(await result).toBe(repo);
    expect(api.init).toHaveBeenCalledWith({
      parent_path: '.',
      folder_name: 'my-app',
    });
  });

  it('creates under a parent directory picked with the folder picker', async () => {
    api.pickFolder.mockResolvedValue('/home/me/src');
    const { result } = await openNew();
    fireEvent.change(screen.getByLabelText(/Repository Name/), {
      target: { value: 'my-app' },
    });
    fireEvent.change(screen.getByLabelText('Parent Directory'), {
      target: { value: '/tmp' },
    });
    const pickButton = screen
      .getByLabelText('Parent Directory')
      .parentElement!.querySelector('button')!;
    fireEvent.click(pickButton);
    await waitFor(() =>
      expect(
        (screen.getByLabelText('Parent Directory') as HTMLInputElement).value
      ).toBe('/home/me/src')
    );
    expect(api.pickFolder).toHaveBeenCalledWith(
      expect.objectContaining({ value: '/tmp' })
    );

    fireEvent.click(button('Create Repository'));
    expect(await result).toBe(repo);
    expect(api.init).toHaveBeenCalledWith({
      parent_path: '/home/me/src',
      folder_name: 'my-app',
    });
  });

  it('shows a creation error and stays open', async () => {
    api.init.mockRejectedValue(new Error('folder exists'));
    await openNew();
    fireEvent.change(screen.getByLabelText(/Repository Name/), {
      target: { value: 'my-app' },
    });
    fireEvent.click(button('Create Repository'));
    expect(await screen.findByText('folder exists')).toBeTruthy();
    expect(button('Create Repository').disabled).toBe(false);
  });
});

describe('RepoPickerDialog: navigation', () => {
  it('goes back to the options, clearing the error', async () => {
    api.init.mockRejectedValue(new Error('folder exists'));
    await show();
    fireEvent.click(screen.getByText('Create New Repository'));
    fireEvent.change(screen.getByLabelText(/Repository Name/), {
      target: { value: 'x' },
    });
    fireEvent.click(button('Create Repository'));
    await screen.findByText('folder exists');

    fireEvent.click(button('Back to options'));
    expect(screen.getByText('From Git Repository')).toBeTruthy();
    expect(screen.queryByText('folder exists')).toBeNull();
  });

  it('closing resolves null', async () => {
    const { result } = await show();
    fireEvent.click(button('Close'));
    expect(await result).toBeNull();
  });
});
