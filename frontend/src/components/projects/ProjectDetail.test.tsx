import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Project } from 'shared/types';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

const mocks = vi.hoisted(() => ({
  navigate: vi.fn(),
  deleteProject: vi.fn(),
  projects: {
    projectsById: {} as Record<string, Project>,
    isLoading: false,
    error: null as Error | null,
  },
}));

vi.mock('@/hooks', () => ({
  useNavigateWithSearch: () => mocks.navigate,
}));

vi.mock('@/hooks/useProjects', () => ({
  useProjects: () => mocks.projects,
}));

vi.mock('@/lib/api', () => ({
  projectsApi: { delete: mocks.deleteProject },
}));

import { ProjectDetail } from './ProjectDetail';

const project = {
  id: 'p1',
  name: 'My Project',
  default_agent_working_dir: null,
  remote_project_id: null,
  created_at: '2025-03-04T12:00:00Z' as unknown as Date,
  updated_at: '2025-03-05T12:00:00Z' as unknown as Date,
} as Project;

function renderDetail(projectId = 'p1') {
  const onBack = vi.fn();
  render(<ProjectDetail projectId={projectId} onBack={onBack} />);
  return { onBack };
}

const button = (name: string) => screen.getByRole('button', { name });

beforeEach(() => {
  mocks.navigate.mockReset();
  mocks.deleteProject.mockReset().mockResolvedValue(undefined);
  mocks.projects = {
    projectsById: { p1: project },
    isLoading: false,
    error: null,
  };
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe('ProjectDetail', () => {
  it('shows a spinner while projects load', () => {
    mocks.projects = { projectsById: {}, isLoading: true, error: null };
    renderDetail();

    expect(screen.getByText('Loading project...')).not.toBeNull();
  });

  it('shows the project name and id', () => {
    renderDetail();

    expect(screen.getByRole('heading', { name: 'My Project' })).not.toBeNull();
    expect(screen.getByText('p1')).not.toBeNull();
  });

  it('says the project was not found for an unknown id', () => {
    renderDetail('nope');

    expect(screen.getByText('projectNotFound')).not.toBeNull();
    expect(screen.queryByRole('heading', { name: 'My Project' })).toBeNull();
  });

  it('shows the stream error instead of the project', () => {
    mocks.projects.error = new Error('stream broke');
    renderDetail();

    expect(screen.getByText('stream broke')).not.toBeNull();
    expect(screen.queryByRole('heading', { name: 'My Project' })).toBeNull();
  });

  it('both back buttons on the not-found page call onBack', () => {
    const { onBack } = renderDetail('nope');

    for (const el of screen.getAllByRole('button', {
      name: /Back to Projects/,
    })) {
      fireEvent.click(el);
    }

    expect(onBack).toHaveBeenCalledTimes(2);
  });

  it('back calls onBack', () => {
    const { onBack } = renderDetail();

    fireEvent.click(button('Back to Projects'));

    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it("'View Tasks' opens the project's task board", () => {
    renderDetail();

    fireEvent.click(button('View Tasks'));

    expect(mocks.navigate).toHaveBeenCalledWith('/local-projects/p1/tasks');
  });

  it("'Edit' opens the project's settings", () => {
    renderDetail();

    fireEvent.click(button('Edit'));

    expect(mocks.navigate).toHaveBeenCalledWith(
      '/settings/projects?projectId=p1'
    );
  });
});

describe('ProjectDetail delete', () => {
  it('deletes after confirmation, then goes back', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    const { onBack } = renderDetail();

    fireEvent.click(button('Delete'));

    expect(window.confirm).toHaveBeenCalledWith(
      expect.stringContaining('"My Project"')
    );
    await vi.waitFor(() => expect(onBack).toHaveBeenCalledTimes(1));
    expect(mocks.deleteProject).toHaveBeenCalledWith('p1');
  });

  it('does nothing if the user cancels', () => {
    vi.spyOn(window, 'confirm').mockReturnValue(false);
    const { onBack } = renderDetail();

    fireEvent.click(button('Delete'));

    expect(mocks.deleteProject).not.toHaveBeenCalled();
    expect(onBack).not.toHaveBeenCalled();
  });

  it('shows the failure for five seconds and stays on the page', async () => {
    vi.useFakeTimers();
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    vi.spyOn(console, 'error').mockImplementation(() => {});
    mocks.deleteProject.mockRejectedValue(new Error('has running tasks'));
    const { onBack } = renderDetail();

    fireEvent.click(button('Delete'));
    await act(async () => {});

    expect(screen.getByText('has running tasks')).not.toBeNull();
    expect(onBack).not.toHaveBeenCalled();

    act(() => vi.advanceTimersByTime(4999));
    expect(screen.queryByText('has running tasks')).not.toBeNull();
    act(() => vi.advanceTimersByTime(1));
    expect(screen.queryByText('has running tasks')).toBeNull();
  });

  it('falls back to a generic message when the error has none', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    vi.spyOn(console, 'error').mockImplementation(() => {});
    mocks.deleteProject.mockRejectedValue(new Error(''));
    renderDetail();

    fireEvent.click(button('Delete'));

    await vi.waitFor(() =>
      expect(screen.getByText('errors.deleteFailed')).not.toBeNull()
    );
  });
});
