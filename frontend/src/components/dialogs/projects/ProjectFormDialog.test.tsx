import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { QueryClientProvider } from '@tanstack/react-query';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Project, Repo } from 'shared/types';
import { makeQueryClient } from '@/test/render';

const spies = vi.hoisted(() => ({
  pickRepo: vi.fn(),
  create: vi.fn(),
}));

vi.mock('@/lib/api', () => ({ projectsApi: { create: spies.create } }));
vi.mock('@/components/dialogs/shared/RepoPickerDialog', () => ({
  RepoPickerDialog: { show: spies.pickRepo },
}));

import {
  ProjectFormDialog,
  type ProjectFormDialogResult,
} from './ProjectFormDialog';

const project = { id: 'proj-1', name: 'my-app' } as Project;

const show = async () => {
  render(
    <QueryClientProvider client={makeQueryClient()}>
      <NiceModal.Provider>
        <div />
      </NiceModal.Provider>
    </QueryClientProvider>
  );
  let result!: Promise<ProjectFormDialogResult>;
  await act(async () => {
    result = ProjectFormDialog.show({});
  });
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

beforeEach(() => {
  spies.pickRepo.mockReset();
  spies.create.mockReset();
  vi.spyOn(console, 'error').mockImplementation(() => {});
});

afterEach(async () => {
  await act(async () => ProjectFormDialog.remove());
  cleanup();
});

describe('ProjectFormDialog', () => {
  it('creates a project from the picked repo, named after it', async () => {
    spies.pickRepo.mockResolvedValue({
      display_name: 'My App',
      name: 'my-app',
      path: '/code/my-app',
    } as Repo);
    spies.create.mockResolvedValue(project);
    const { result } = await show();

    expect(await result).toEqual({ status: 'saved', project });
    expect(spies.pickRepo).toHaveBeenCalledTimes(1);
    expect(spies.create).toHaveBeenCalledWith({
      name: 'My App',
      repositories: [{ display_name: 'My App', git_repo_path: '/code/my-app' }],
    });
  });

  it('falls back to the repo name when it has no display name', async () => {
    spies.pickRepo.mockResolvedValue({
      display_name: '',
      name: 'my-app',
      path: '/code/my-app',
    } as Repo);
    spies.create.mockResolvedValue(project);
    const { result } = await show();
    await result;
    expect(spies.create.mock.calls[0][0].name).toBe('my-app');
  });

  it('shows a progress dialog while creating', async () => {
    spies.pickRepo.mockResolvedValue({ name: 'x', path: '/x' } as Repo);
    spies.create.mockReturnValue(new Promise(() => {}));
    await show();
    expect(await screen.findByText('Creating Project')).toBeTruthy();
  });

  it('cancels when no repo is picked, without creating', async () => {
    spies.pickRepo.mockResolvedValue(null);
    const { result } = await show();
    expect(await result).toEqual({ status: 'canceled' });
    expect(spies.create).not.toHaveBeenCalled();
  });

  // The progress dialog stays open after a failure so the error can be read,
  // and dismissing it settles ProjectList's `await ProjectFormDialog.show()`.
  it('reports a failed create', async () => {
    spies.pickRepo.mockResolvedValue({ name: 'x', path: '/x' } as Repo);
    spies.create.mockRejectedValue(new Error('path already in a project'));
    const { result } = await show();
    await waitFor(() => expect(spies.create).toHaveBeenCalled());
    expect(await screen.findByText('path already in a project')).toBeTruthy();

    // The footer button (the other "Close" is the dialog's corner X).
    fireEvent.click(screen.getAllByRole('button', { name: 'Close' }).at(-1)!);
    expect(await result).toEqual({ status: 'canceled' });
    await waitFor(() =>
      expect(screen.queryByText('path already in a project')).toBeNull()
    );
  });
});
