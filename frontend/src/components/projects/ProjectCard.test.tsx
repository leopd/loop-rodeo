import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ReactNode } from 'react';
import type { Project } from 'shared/types';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { count?: number }) =>
      opts?.count === undefined ? key : `${key}:${opts.count}`,
  }),
}));

// Radix opens its menu on pointer events jsdom doesn't model well, and portals
// the content out of the card. The menu's own behaviour isn't under test —
// what each item does is — so render everything inline as plain elements.
vi.mock('@/components/ui/dropdown-menu.tsx', () => ({
  DropdownMenu: ({ children }: { children: ReactNode }) => <>{children}</>,
  DropdownMenuTrigger: ({
    children,
    onClick,
  }: {
    children: ReactNode;
    onClick?: (e: React.MouseEvent) => void;
  }) => (
    <div data-testid="menu-trigger" onClick={onClick}>
      {children}
    </div>
  ),
  DropdownMenuContent: ({ children }: { children: ReactNode }) => (
    <div>{children}</div>
  ),
  DropdownMenuItem: ({
    children,
    onClick,
  }: {
    children: ReactNode;
    onClick?: (e: React.MouseEvent) => void;
  }) => (
    <button role="menuitem" onClick={onClick}>
      {children}
    </button>
  ),
}));

const mocks = vi.hoisted(() => ({
  navigate: vi.fn(),
  openInEditor: vi.fn(),
  deleteProject: vi.fn(),
  repos: undefined as unknown[] | undefined,
  editorEnabled: true,
}));

vi.mock('@/hooks', () => ({
  useNavigateWithSearch: () => mocks.navigate,
  useProjectRepos: () => ({ data: mocks.repos }),
}));

vi.mock('@/hooks/useOpenProjectInEditor', () => ({
  useOpenProjectInEditor: () => mocks.openInEditor,
}));

vi.mock('@/hooks/useEditorEnabled', () => ({
  useEditorEnabled: () => mocks.editorEnabled,
}));

vi.mock('@/lib/api', () => ({
  projectsApi: { delete: mocks.deleteProject },
}));

import ProjectCard from './ProjectCard';

const project = {
  id: 'p1',
  name: 'My Project',
  default_agent_working_dir: null,
  remote_project_id: null,
  created_at: '2025-03-04T12:00:00Z' as unknown as Date,
  updated_at: '2025-03-04T12:00:00Z' as unknown as Date,
} as Project;

function renderCard(
  overrides: Partial<{
    isFocused: boolean;
    setError: (e: string) => void;
    onEdit: (p: Project) => void;
    activeTasks: number;
  }> = {}
) {
  const props = {
    project,
    isFocused: false,
    setError: vi.fn(),
    onEdit: vi.fn(),
    ...overrides,
  };
  render(<ProjectCard {...props} />);
  return props;
}

const menuItem = (name: string) => screen.getByRole('menuitem', { name });

/** The outermost element ProjectCard renders — the clickable card. */
const card = () => screen.getByText('My Project').closest('.border')!;

beforeEach(() => {
  mocks.navigate.mockReset();
  mocks.openInEditor.mockReset();
  mocks.deleteProject.mockReset().mockResolvedValue(undefined);
  mocks.repos = undefined;
  mocks.editorEnabled = true;
  // jsdom doesn't implement scrolling.
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(cleanup);

describe('ProjectCard', () => {
  it('shows the project name and creation date', () => {
    renderCard();

    expect(screen.getByText('My Project')).not.toBeNull();
    expect(screen.getByText('createdDate')).not.toBeNull();
  });

  it('shows how many agents are busy', () => {
    renderCard({ activeTasks: 3 });

    expect(screen.getByTestId('project-active-agents').textContent).toBe(
      'activeAgents:3'
    );
  });

  it('shows no busy count when no agent is busy', () => {
    renderCard({ activeTasks: 0 });
    expect(screen.queryByTestId('project-active-agents')).toBeNull();
    cleanup();

    renderCard();
    expect(screen.queryByTestId('project-active-agents')).toBeNull();
  });

  it("opens the project's task board when clicked", () => {
    renderCard();

    fireEvent.click(card());

    expect(mocks.navigate).toHaveBeenCalledWith('/local-projects/p1/tasks');
  });

  it('does not open the board when the menu trigger is clicked', () => {
    renderCard();

    fireEvent.click(screen.getByTestId('menu-trigger'));

    expect(mocks.navigate).not.toHaveBeenCalled();
  });

  it('scrolls to and focuses the card when it becomes focused', () => {
    renderCard({ isFocused: true });

    expect(Element.prototype.scrollIntoView).toHaveBeenCalled();
    expect(document.activeElement).toBe(card());
    expect(card().getAttribute('tabindex')).toBe('0');
  });

  it('is not in the tab order when unfocused', () => {
    renderCard({ isFocused: false });

    expect(Element.prototype.scrollIntoView).not.toHaveBeenCalled();
    expect(card().getAttribute('tabindex')).toBe('-1');
  });
});

describe('ProjectCard menu', () => {
  it('"view project" opens the project page, not the board', () => {
    renderCard();

    fireEvent.click(menuItem('viewProject'));

    expect(mocks.navigate).toHaveBeenCalledTimes(1);
    expect(mocks.navigate).toHaveBeenCalledWith('/local-projects/p1');
  });

  it('"edit" hands the project to onEdit without navigating', () => {
    const { onEdit } = renderCard();

    fireEvent.click(menuItem('common:buttons.edit'));

    expect(onEdit).toHaveBeenCalledWith(project);
    expect(mocks.navigate).not.toHaveBeenCalled();
  });

  it('offers "open in IDE" only for a single-repo project', () => {
    mocks.repos = [{ id: 'r1' }, { id: 'r2' }];
    renderCard();
    expect(screen.queryByRole('menuitem', { name: 'openInIDE' })).toBeNull();
    cleanup();

    mocks.repos = [{ id: 'r1' }];
    renderCard();
    fireEvent.click(menuItem('openInIDE'));

    expect(mocks.openInEditor).toHaveBeenCalledTimes(1);
    expect(mocks.navigate).not.toHaveBeenCalled();
  });

  it('hides "open in IDE" when the user does not use an editor', () => {
    mocks.repos = [{ id: 'r1' }];
    mocks.editorEnabled = false;
    renderCard();

    expect(screen.queryByRole('menuitem', { name: 'openInIDE' })).toBeNull();
  });

  it('hides "open in IDE" while repos are still loading', () => {
    mocks.repos = undefined;
    renderCard();

    expect(screen.queryByRole('menuitem', { name: 'openInIDE' })).toBeNull();
  });

  it('"delete" deletes the project after confirmation', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    const { setError } = renderCard();

    fireEvent.click(menuItem('common:buttons.delete'));
    await Promise.resolve();

    expect(window.confirm).toHaveBeenCalledWith(
      expect.stringContaining('"My Project"')
    );
    expect(mocks.deleteProject).toHaveBeenCalledWith('p1');
    expect(setError).not.toHaveBeenCalled();
    expect(mocks.navigate).not.toHaveBeenCalled();
  });

  it('"delete" does nothing if the user cancels', () => {
    vi.spyOn(window, 'confirm').mockReturnValue(false);
    renderCard();

    fireEvent.click(menuItem('common:buttons.delete'));

    expect(mocks.deleteProject).not.toHaveBeenCalled();
  });

  it('"delete" reports a failure through setError', async () => {
    vi.spyOn(window, 'confirm').mockReturnValue(true);
    vi.spyOn(console, 'error').mockImplementation(() => {});
    mocks.deleteProject.mockRejectedValue(new Error('nope'));
    const { setError } = renderCard();

    fireEvent.click(menuItem('common:buttons.delete'));
    await vi.waitFor(() =>
      expect(setError).toHaveBeenCalledWith('Failed to delete project')
    );
  });
});
