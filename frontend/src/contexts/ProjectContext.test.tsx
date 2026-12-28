import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render } from '@testing-library/react';
import { MemoryRouter, useNavigate } from 'react-router-dom';
import { makeProject } from '@/test/settingsFixtures';
import { ProjectProvider, useProject } from './ProjectContext';

const projects = vi.hoisted(() => ({
  byId: {} as Record<string, unknown>,
  error: null as Error | null,
}));
vi.mock('@/hooks/useProjects', () => ({
  useProjects: () => ({
    projects: Object.values(projects.byId),
    projectsById: projects.byId,
    isLoading: false,
    isConnected: true,
    error: projects.error,
  }),
}));

let seen: ReturnType<typeof useProject>;
let navigate: ReturnType<typeof useNavigate>;
function Probe() {
  seen = useProject();
  navigate = useNavigate();
  return null;
}

function renderAt(path: string) {
  return render(
    <MemoryRouter initialEntries={[path]}>
      <ProjectProvider>
        <Probe />
      </ProjectProvider>
    </MemoryRouter>
  );
}

beforeEach(() => {
  projects.byId = {
    p1: makeProject({ id: 'p1', name: 'Alpha' }),
    p2: makeProject({ id: 'p2', name: 'Beta' }),
  };
  projects.error = null;
});
afterEach(cleanup);

describe('ProjectProvider', () => {
  it('takes the project from the /local-projects/:id route', () => {
    renderAt('/local-projects/p1/tasks/t1');
    expect(seen.projectId).toBe('p1');
    expect(seen.project?.name).toBe('Alpha');
    expect(document.title).toBe('Alpha | Loop Rodeo');
  });

  it('follows navigation to another project and away from projects', () => {
    renderAt('/local-projects/p1');
    act(() => navigate('/local-projects/p2/tasks'));
    expect(seen.project?.name).toBe('Beta');
    expect(document.title).toBe('Beta | Loop Rodeo');

    act(() => navigate('/settings/general'));
    expect(seen.projectId).toBeUndefined();
    expect(seen.project).toBeUndefined();
    expect(document.title).toBe('Loop Rodeo');
  });

  it('has an id but no project while it is unknown', () => {
    renderAt('/local-projects/missing/tasks');
    expect(seen.projectId).toBe('missing');
    expect(seen.project).toBeUndefined();
    expect(document.title).toBe('Loop Rodeo');
  });

  it('exposes stream errors', () => {
    projects.error = new Error('ws closed');
    renderAt('/');
    expect(seen.isError).toBe(true);
    expect(seen.error?.message).toBe('ws closed');
  });

  it('throws outside the provider', () => {
    function Bare() {
      useProject();
      return null;
    }
    vi.spyOn(console, 'error').mockImplementation(() => {});
    expect(() => render(<Bare />)).toThrow(/within a ProjectProvider/);
  });
});
