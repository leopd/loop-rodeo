import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  act,
  cleanup,
  fireEvent,
  screen,
  waitFor,
} from '@testing-library/react';
import { useLocation } from 'react-router-dom';
import type { Project } from 'shared/types';
import { renderWithProviders } from '@/test/render';
import { makeProject, makeRepo } from '@/test/settingsFixtures';
import { ProjectSettings } from './ProjectSettings';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));

const projectsHook = vi.hoisted(() => ({
  projects: [] as Project[],
  isLoading: false,
  error: null as Error | null,
  listeners: new Set<() => void>(),
}));
vi.mock('@/hooks/useProjects', async () => {
  const { useEffect, useState } =
    await vi.importActual<typeof import('react')>('react');
  return {
    useProjects: () => {
      // `streamProjects` stands in for the websocket delivering a change.
      const [, setVersion] = useState(0);
      useEffect(() => {
        const bump = () => setVersion((v) => v + 1);
        projectsHook.listeners.add(bump);
        return () => {
          projectsHook.listeners.delete(bump);
        };
      }, []);
      return projectsHook;
    },
  };
});

function streamProjects(projects: Project[]) {
  projectsHook.projects = projects;
  act(() => projectsHook.listeners.forEach((bump) => bump()));
}

const api = vi.hoisted(() => ({
  update: vi.fn(),
  getRepositories: vi.fn(),
  addRepository: vi.fn(),
  deleteRepository: vi.fn(),
  reorderRepositories: vi.fn(),
}));
// The page saves through the real useProjectMutations; only the network is
// stubbed.
vi.mock('@/lib/api', () => ({ projectsApi: api, repoApi: {} }));

const repoPicker = vi.hoisted(() => ({ show: vi.fn() }));
vi.mock('@/components/dialogs/shared/RepoPickerDialog', () => ({
  RepoPickerDialog: repoPicker,
}));

function Location() {
  const { pathname, search } = useLocation();
  return <output data-testid="location">{pathname + search}</output>;
}

const renderPage = (route = '/settings/projects?projectId=p1') =>
  renderWithProviders(
    <>
      <ProjectSettings />
      <Location />
    </>,
    { route }
  );

const P1 = makeProject({ id: 'p1', name: 'Kanban' });
const P2 = makeProject({ id: 'p2', name: 'Website', agent_prompt: 'Be nice' });
const R1 = makeRepo({ id: 'r1', display_name: 'frontend' });
const R2 = makeRepo({ id: 'r2', display_name: 'backend' });

const location = () => screen.getByTestId('location').textContent;
const nameInput = () =>
  screen.getByLabelText(
    'settings.projects.general.name.label'
  ) as HTMLInputElement;
const promptInput = () =>
  screen.getByLabelText(
    'settings.projects.general.agentPrompt.label'
  ) as HTMLTextAreaElement;
const projectSelect = () =>
  screen.getByLabelText(
    'settings.projects.selector.label'
  ) as HTMLSelectElement;
// With unsaved changes the save bar appears twice (in the card and sticky);
// the first is the one in the card.
const saveButton = () =>
  screen.getAllByRole('button', {
    name: 'settings.projects.save.button',
  })[0] as HTMLButtonElement;
const discardButton = () =>
  screen.getAllByRole('button', {
    name: 'settings.projects.save.discard',
  })[0] as HTMLButtonElement;
const unsaved = () =>
  screen.queryAllByText('settings.projects.save.unsavedChanges');
const type = (el: HTMLElement, value: string) =>
  fireEvent.change(el, { target: { value } });
const click = (el: HTMLElement) =>
  act(async () => {
    fireEvent.click(el);
  });
const repoNames = () =>
  screen
    .getAllByTitle('Delete repository')
    .map((b) => b.parentElement?.querySelector('.font-medium')?.textContent);
const moveButton = (name: string, direction: 'up' | 'down') =>
  screen.getByRole('button', {
    name: `Move ${name} ${direction}`,
  }) as HTMLButtonElement;
const waitForRepos = () =>
  waitFor(() =>
    expect(screen.queryByText('Loading repositories...')).toBeNull()
  );

beforeEach(() => {
  projectsHook.projects = [P1, P2];
  projectsHook.isLoading = false;
  projectsHook.error = null;
  api.update.mockReset();
  api.getRepositories.mockReset().mockResolvedValue([R1]);
  api.addRepository.mockReset();
  api.deleteRepository.mockReset().mockResolvedValue(undefined);
  api.reorderRepositories.mockReset();
  repoPicker.show.mockReset();
});
afterEach(cleanup);

describe('ProjectSettings', () => {
  it('shows a spinner while projects load', () => {
    projectsHook.isLoading = true;
    renderPage();
    expect(screen.queryByText('settings.projects.loading')).not.toBeNull();
  });

  it('shows the error when projects fail to load', () => {
    projectsHook.error = new Error('socket closed');
    renderPage();
    expect(screen.queryByText('socket closed')).not.toBeNull();
  });

  it('shows only the picker until a project is chosen', () => {
    renderPage('/settings/projects');

    expect(projectSelect().value).toBe('');
    expect(
      screen.queryByLabelText('settings.projects.general.name.label')
    ).toBeNull();
    expect(api.getRepositories).not.toHaveBeenCalled();
  });

  it('loads the project named in the URL, with its repositories', async () => {
    renderPage('/settings/projects?projectId=p2');
    await waitForRepos();

    expect(projectSelect().value).toBe('p2');
    expect(nameInput().value).toBe('Website');
    expect(promptInput().value).toBe('Be nice');
    expect(api.getRepositories).toHaveBeenCalledWith('p2');
    expect(screen.queryByText('frontend')).not.toBeNull();
    expect(unsaved()).toHaveLength(0);
    expect(saveButton().disabled).toBe(true);
  });

  it('puts the chosen project in the URL', async () => {
    renderPage('/settings/projects');

    type(projectSelect(), 'p1');
    await waitForRepos();

    expect(location()).toBe('/settings/projects?projectId=p1');
    expect(nameInput().value).toBe('Kanban');
  });

  it('saves the trimmed name and the prompt', async () => {
    const saved = { ...P1, name: 'Board', agent_prompt: 'Use pnpm' };
    api.update.mockImplementation(async () => {
      // The live projects stream reports the change before the response.
      projectsHook.projects = [saved, P2];
      return saved;
    });
    renderPage();
    await waitForRepos();

    type(nameInput(), '  Board ');
    type(promptInput(), 'Use pnpm');
    expect(unsaved().length).toBeGreaterThan(0);
    expect(saveButton().disabled).toBe(false);
    await click(saveButton());

    expect(api.update).toHaveBeenCalledWith('p1', {
      name: 'Board',
      agent_prompt: 'Use pnpm',
    });
    await waitFor(() =>
      expect(
        screen.queryByText('settings.projects.save.success')
      ).not.toBeNull()
    );
    expect(nameInput().value).toBe('Board');
    expect(unsaved()).toHaveLength(0);
    expect(saveButton().disabled).toBe(true);
  });

  // The save response can arrive before the live projects stream has the new
  // row; the stale streamed copy must not replace what was just saved.
  it('keeps the saved values when the projects stream lags behind', async () => {
    const saved = { ...P1, name: 'Board' };
    api.update.mockResolvedValue(saved);
    renderPage();
    await waitForRepos();

    type(nameInput(), 'Board');
    await click(saveButton());
    await waitFor(() =>
      expect(
        screen.queryByText('settings.projects.save.success')
      ).not.toBeNull()
    );
    expect(nameInput().value).toBe('Board');
    expect(unsaved()).toHaveLength(0);

    // The stream catches up.
    streamProjects([saved, P2]);
    expect(nameInput().value).toBe('Board');
    expect(unsaved()).toHaveLength(0);
  });

  it('saves a cleared prompt as blank', async () => {
    projectsHook.projects = [makeProject({ id: 'p1', agent_prompt: 'Old' })];
    api.update.mockResolvedValue(makeProject({ id: 'p1' }));
    renderPage();
    await waitForRepos();

    type(promptInput(), '');
    await click(saveButton());

    expect(api.update).toHaveBeenCalledWith('p1', {
      name: 'Kanban',
      agent_prompt: '',
    });
  });

  it('shows the server error and keeps the edit when saving fails', async () => {
    api.update.mockRejectedValue(new Error('name taken'));
    vi.spyOn(console, 'error').mockImplementation(() => {});
    renderPage();
    await waitForRepos();

    type(nameInput(), 'Board');
    await click(saveButton());

    await waitFor(() =>
      expect(screen.queryByText('name taken')).not.toBeNull()
    );
    expect(nameInput().value).toBe('Board');
    expect(saveButton().disabled).toBe(false);
  });

  it('discards edits back to the saved project', async () => {
    renderPage();
    await waitForRepos();

    type(nameInput(), 'Board');
    fireEvent.click(discardButton());

    expect(nameInput().value).toBe('Kanban');
    expect(unsaved()).toHaveLength(0);
    expect(api.update).not.toHaveBeenCalled();
  });

  it('asks before switching away from unsaved changes, and stays if told to', async () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
    renderPage();
    await waitForRepos();

    type(nameInput(), 'Board');
    type(projectSelect(), 'p2');

    expect(confirm).toHaveBeenCalledWith(
      'settings.projects.save.confirmSwitch'
    );
    expect(location()).toBe('/settings/projects?projectId=p1');
    expect(nameInput().value).toBe('Board');
  });

  it('switches and drops the edit once confirmed', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    renderPage();
    await waitForRepos();

    type(nameInput(), 'Board');
    type(projectSelect(), 'p2');
    await waitForRepos();

    expect(location()).toBe('/settings/projects?projectId=p2');
    expect(nameInput().value).toBe('Website');
  });

  it('switches without asking when nothing is unsaved', async () => {
    const confirm = vi.spyOn(window, 'confirm');
    renderPage();
    await waitForRepos();

    type(projectSelect(), 'p2');
    await waitForRepos();

    expect(confirm).not.toHaveBeenCalled();
    expect(nameInput().value).toBe('Website');
  });

  it('warns before leaving the page only while there are unsaved changes', async () => {
    renderPage();
    await waitForRepos();
    const leave = () => {
      const e = new Event('beforeunload', { cancelable: true });
      window.dispatchEvent(e);
      return e.defaultPrevented;
    };

    expect(leave()).toBe(false);
    type(nameInput(), 'Board');
    expect(leave()).toBe(true);
  });

  describe('repositories', () => {
    it('adds the picked repository', async () => {
      repoPicker.show.mockResolvedValue({
        ...R2,
        display_name: 'backend',
        path: '/src/backend',
      });
      api.addRepository.mockResolvedValue(R2);
      renderPage();
      await waitForRepos();

      await click(screen.getByRole('button', { name: 'Add Repository' }));

      expect(api.addRepository).toHaveBeenCalledWith('p1', {
        display_name: 'backend',
        git_repo_path: '/src/backend',
      });
      expect(screen.queryByText('backend')).not.toBeNull();
      expect(screen.queryByText('frontend')).not.toBeNull();
    });

    it('does not add a repository the project already has', async () => {
      repoPicker.show.mockResolvedValue(R1);
      renderPage();
      await waitForRepos();

      await click(screen.getByRole('button', { name: 'Add Repository' }));

      expect(api.addRepository).not.toHaveBeenCalled();
    });

    it('shows the error when adding fails', async () => {
      repoPicker.show.mockResolvedValue(R2);
      api.addRepository.mockRejectedValue(new Error('not a git repo'));
      renderPage();
      await waitForRepos();

      await click(screen.getByRole('button', { name: 'Add Repository' }));

      expect(screen.queryByText('not a git repo')).not.toBeNull();
    });

    it('removes a repository', async () => {
      api.getRepositories.mockResolvedValue([R1, R2]);
      renderPage();
      await waitForRepos();

      const [first] = screen.getAllByTitle('Delete repository');
      await click(first);

      expect(api.deleteRepository).toHaveBeenCalledWith('p1', 'r1');
      expect(screen.queryByText('frontend')).toBeNull();
      expect(screen.queryByText('backend')).not.toBeNull();
      // The delete button doesn't also open the repo.
      expect(location()).toBe('/settings/projects?projectId=p1');
    });

    it('shows the error when the list fails to load', async () => {
      api.getRepositories.mockRejectedValue(new Error('db locked'));
      renderPage();
      await waitForRepos();

      expect(screen.queryByText('db locked')).not.toBeNull();
      expect(screen.queryByText('No repositories configured')).not.toBeNull();
    });

    it("opens a repository's settings when clicked", async () => {
      renderPage();
      await waitForRepos();

      fireEvent.click(screen.getByText('frontend'));

      expect(location()).toBe('/settings/repos?repoId=r1');
    });

    describe('reordering', () => {
      const R3 = makeRepo({ id: 'r3', display_name: 'docs' });

      it('moves a repository down and saves the whole order', async () => {
        api.getRepositories.mockResolvedValue([R1, R2, R3]);
        api.reorderRepositories.mockResolvedValue([R2, R1, R3]);
        renderPage();
        await waitForRepos();

        await click(moveButton('frontend', 'down'));

        expect(api.reorderRepositories).toHaveBeenCalledWith('p1', [
          'r2',
          'r1',
          'r3',
        ]);
        expect(repoNames()).toEqual(['backend', 'frontend', 'docs']);
        // Moving doesn't also open the repo.
        expect(location()).toBe('/settings/projects?projectId=p1');
      });

      it('moves a repository up', async () => {
        api.getRepositories.mockResolvedValue([R1, R2, R3]);
        api.reorderRepositories.mockResolvedValue([R1, R3, R2]);
        renderPage();
        await waitForRepos();

        await click(moveButton('docs', 'up'));

        expect(api.reorderRepositories).toHaveBeenCalledWith('p1', [
          'r1',
          'r3',
          'r2',
        ]);
        expect(repoNames()).toEqual(['frontend', 'docs', 'backend']);
      });

      it('shows the order the server saved', async () => {
        api.getRepositories.mockResolvedValue([R1, R2, R3]);
        // E.g. another tab moved docs first meanwhile.
        api.reorderRepositories.mockResolvedValue([R3, R2, R1]);
        renderPage();
        await waitForRepos();

        await click(moveButton('frontend', 'down'));

        await waitFor(() =>
          expect(repoNames()).toEqual(['docs', 'backend', 'frontend'])
        );
      });

      it('cannot move past either end', async () => {
        api.getRepositories.mockResolvedValue([R1, R2]);
        renderPage();
        await waitForRepos();

        expect(moveButton('frontend', 'up').disabled).toBe(true);
        expect(moveButton('frontend', 'down').disabled).toBe(false);
        expect(moveButton('backend', 'up').disabled).toBe(false);
        expect(moveButton('backend', 'down').disabled).toBe(true);
      });

      it('has no move buttons for a single repository', async () => {
        api.getRepositories.mockResolvedValue([R1]);
        renderPage();
        await waitForRepos();

        expect(screen.queryByRole('button', { name: /^Move / })).toBeNull();
      });

      it('puts the order back and shows the error when saving fails', async () => {
        api.getRepositories.mockResolvedValue([R1, R2]);
        api.reorderRepositories.mockRejectedValue(new Error('db locked'));
        renderPage();
        await waitForRepos();

        await click(moveButton('frontend', 'down'));

        await waitFor(() =>
          expect(screen.queryByText('db locked')).not.toBeNull()
        );
        expect(repoNames()).toEqual(['frontend', 'backend']);
      });

      it('ignores moves while a save is in flight', async () => {
        api.getRepositories.mockResolvedValue([R1, R2, R3]);
        let resolve: (repos: unknown) => void = () => {};
        api.reorderRepositories.mockReturnValue(
          new Promise((r) => {
            resolve = r;
          })
        );
        renderPage();
        await waitForRepos();

        await click(moveButton('frontend', 'down'));
        expect(moveButton('docs', 'up').disabled).toBe(true);
        await click(moveButton('docs', 'up'));

        expect(api.reorderRepositories).toHaveBeenCalledTimes(1);
        expect(location()).toBe('/settings/projects?projectId=p1');
        await act(async () => resolve([R2, R1, R3]));
        expect(moveButton('docs', 'up').disabled).toBe(false);
      });
    });
  });
});
