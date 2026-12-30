import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPortal } from 'react-dom';
import type { ComponentProps } from 'react';
import type { DragEndEvent } from '@dnd-kit/core';
import type { Project } from 'shared/types';

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));

const mocks = vi.hoisted(() => ({
  navigate: vi.fn(),
  showDialog: vi.fn(),
  keyCreate: null as null | { handler: () => void; scope: unknown },
  projects: {
    projects: [] as Project[],
    isLoading: false,
    error: null as Error | null,
  },
  cards: [] as Array<{
    project: Project;
    isFocused: boolean;
    setError: (e: string) => void;
    onEdit: (p: Project) => void;
    activeTasks?: number;
  }>,
  clicked: [] as string[],
  dragStarts: [] as string[],
  dndProps: null as null | { onDragEnd?: (e: DragEndEvent) => void },
  reorder: vi.fn(),
  activeCounts: {} as Record<string, number>,
}));

vi.mock('@/lib/api', () => ({
  projectsApi: { reorder: mocks.reorder },
}));

// The real DndContext, so drags run through the real sensors; wrapped only to
// record drag starts and to let tests drop a card without measuring layout
// (jsdom gives every element a zero-size rect).
vi.mock('@dnd-kit/core', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@dnd-kit/core')>();
  return {
    ...actual,
    DndContext: (props: ComponentProps<typeof actual.DndContext>) => {
      mocks.dndProps = props;
      return (
        <actual.DndContext
          {...props}
          onDragStart={(e) => {
            mocks.dragStarts.push(String(e.active.id));
            props.onDragStart?.(e);
          }}
        />
      );
    },
  };
});

vi.mock('react-router-dom', () => ({
  useNavigate: () => mocks.navigate,
}));

vi.mock('@/hooks/useProjects', () => ({
  useProjects: () => mocks.projects,
}));

vi.mock('@/hooks/useProjectActiveCounts', () => ({
  useProjectActiveCounts: () => mocks.activeCounts,
}));

vi.mock('@/components/dialogs/projects/ProjectFormDialog', () => ({
  ProjectFormDialog: { show: mocks.showDialog },
}));

vi.mock('@/keyboard', () => ({
  Scope: { PROJECTS: 'projects' },
  useKeyCreate: (handler: () => void, opts: { scope: unknown }) => {
    mocks.keyCreate = { handler, scope: opts.scope };
  },
}));

// ProjectCard has its own tests; here we only care what the list hands it.
// The stub keeps the shape that matters for dragging: a focusable, clickable
// root, a button inside it, and a menu portaled out to <body>.
vi.mock('@/components/projects/ProjectCard.tsx', () => ({
  default: (props: (typeof mocks.cards)[number]) => {
    mocks.cards.push(props);
    const id = props.project.id;
    return (
      <div
        data-testid="project-card"
        data-focused={props.isFocused}
        tabIndex={0}
        onClick={() => mocks.clicked.push(id)}
      >
        <span data-testid="card-name">{props.project.name}</span>
        <button>{`inner-${id}`}</button>
        {createPortal(<button>{`menu-${id}`}</button>, document.body)}
      </div>
    );
  },
}));

import { ProjectList } from './ProjectList';

function project(id: string): Project {
  return {
    id,
    name: `Project ${id}`,
    default_agent_working_dir: null,
    agent_prompt: null,
    remote_project_id: null,
    created_at: '2025-01-01T00:00:00Z' as unknown as Date,
    updated_at: '2025-01-01T00:00:00Z' as unknown as Date,
    sort_order: 0,
  };
}

/** Props of the most recent render of each card, by project id. */
function latestCards() {
  const byId = new Map<string, (typeof mocks.cards)[number]>();
  for (const props of mocks.cards) byId.set(props.project.id, props);
  return byId;
}

const renderedNames = () =>
  screen.queryAllByTestId('card-name').map((el) => el.textContent);

beforeEach(() => {
  mocks.navigate.mockReset();
  mocks.showDialog.mockReset().mockResolvedValue({ status: 'saved' });
  mocks.keyCreate = null;
  mocks.projects = { projects: [], isLoading: false, error: null };
  mocks.cards = [];
  mocks.clicked = [];
  mocks.dragStarts = [];
  mocks.dndProps = null;
  mocks.reorder.mockReset().mockResolvedValue([]);
  mocks.activeCounts = {};
});

afterEach(cleanup);

describe('ProjectList', () => {
  it('shows a spinner while projects load', () => {
    mocks.projects = { projects: [], isLoading: true, error: null };
    render(<ProjectList />);

    expect(screen.getByText('loading')).not.toBeNull();
    expect(renderedNames()).toEqual([]);
  });

  it('shows the empty state when there are no projects', () => {
    render(<ProjectList />);

    expect(screen.getByText('empty.title')).not.toBeNull();
    expect(renderedNames()).toEqual([]);
  });

  it('renders a card per project, in the order useProjects gives', () => {
    mocks.projects.projects = [project('b'), project('a'), project('c')];
    render(<ProjectList />);

    expect(renderedNames()).toEqual(['Project b', 'Project a', 'Project c']);
  });

  it('hands each card its busy-task count, zero when it has none', () => {
    mocks.projects.projects = [project('a'), project('b')];
    mocks.activeCounts = { b: 2 };
    render(<ProjectList />);

    const cards = latestCards();
    expect(cards.get('a')!.activeTasks).toBe(0);
    expect(cards.get('b')!.activeTasks).toBe(2);
  });

  it('focuses the first project once projects load', () => {
    mocks.projects.projects = [project('a'), project('b')];
    render(<ProjectList />);

    const cards = latestCards();
    expect(cards.get('a')!.isFocused).toBe(true);
    expect(cards.get('b')!.isFocused).toBe(false);
  });

  it('moves focus to the new first project if the focused one disappears', () => {
    mocks.projects.projects = [project('a'), project('b')];
    const { rerender } = render(<ProjectList />);

    mocks.projects = { ...mocks.projects, projects: [project('b')] };
    rerender(<ProjectList />);

    expect(latestCards().get('b')!.isFocused).toBe(true);
  });

  it('shows the stream error', () => {
    mocks.projects.error = new Error('stream broke');
    render(<ProjectList />);

    expect(screen.getByText('stream broke')).not.toBeNull();
  });

  it('shows errors reported by a card', () => {
    mocks.projects.projects = [project('a')];
    render(<ProjectList />);

    act(() => latestCards().get('a')!.setError('Failed to delete project'));

    expect(screen.getByText('Failed to delete project')).not.toBeNull();
  });

  it("sends 'edit' to the project's settings page", () => {
    mocks.projects.projects = [project('a')];
    render(<ProjectList />);

    latestCards().get('a')!.onEdit(project('a'));

    expect(mocks.navigate).toHaveBeenCalledWith(
      '/settings/projects?projectId=a'
    );
  });
});

describe('ProjectList project creation', () => {
  it('opens the create dialog from the header button', () => {
    mocks.projects.projects = [project('a')];
    render(<ProjectList />);

    fireEvent.click(screen.getByRole('button', { name: 'createProject' }));

    expect(mocks.showDialog).toHaveBeenCalledWith({});
  });

  it('opens the create dialog from the empty state', () => {
    render(<ProjectList />);

    fireEvent.click(screen.getByRole('button', { name: 'empty.createFirst' }));

    expect(mocks.showDialog).toHaveBeenCalledWith({});
  });

  it('binds the create shortcut in the projects scope', () => {
    render(<ProjectList />);

    expect(mocks.keyCreate?.scope).toBe('projects');
    mocks.keyCreate!.handler();
    expect(mocks.showDialog).toHaveBeenCalledWith({});
  });

  it('swallows a cancelled dialog', async () => {
    mocks.showDialog.mockRejectedValue(new Error('cancelled'));
    render(<ProjectList />);

    fireEvent.click(screen.getByRole('button', { name: 'createProject' }));
    await act(async () => {});

    expect(screen.queryByRole('alert')).toBeNull();
  });
});

describe('ProjectList reordering', () => {
  const drop = (activeId: string, overId: string | null) =>
    act(() =>
      mocks.dndProps!.onDragEnd!({
        active: { id: activeId },
        over: overId === null ? null : { id: overId },
      } as DragEndEvent)
    );

  beforeEach(() => {
    mocks.projects.projects = [project('a'), project('b'), project('c')];
  });

  it('moves a dropped card immediately and saves the new order', () => {
    render(<ProjectList />);

    drop('a', 'c');

    expect(renderedNames()).toEqual(['Project b', 'Project c', 'Project a']);
    expect(mocks.reorder).toHaveBeenCalledWith(['b', 'c', 'a']);
  });

  it('does nothing when dropped outside any card', () => {
    render(<ProjectList />);

    drop('a', null);

    expect(renderedNames()).toEqual(['Project a', 'Project b', 'Project c']);
    expect(mocks.reorder).not.toHaveBeenCalled();
  });

  it('snaps back and shows an error when saving fails', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    mocks.reorder.mockRejectedValue(new Error('nope'));
    render(<ProjectList />);

    drop('a', 'c');
    await act(async () => {});

    expect(renderedNames()).toEqual(['Project a', 'Project b', 'Project c']);
    expect(screen.getByText('errors.reorderFailed')).not.toBeNull();
  });
});

describe('ProjectList dragging with the pointer', () => {
  const card = (name: string) =>
    screen
      .getByText(`Project ${name}`)
      .closest<HTMLElement>('[data-testid="project-card"]')!;

  /** Press at the origin, move `dx` px right, release, and click. */
  function pressMoveRelease(target: HTMLElement, dx: number) {
    fireEvent.pointerDown(target, {
      button: 0,
      isPrimary: true,
      clientX: 0,
      clientY: 0,
    });
    fireEvent.pointerMove(document, { clientX: dx, clientY: 0 });
    fireEvent.pointerUp(document, { clientX: dx, clientY: 0 });
    fireEvent.click(target);
  }

  beforeEach(() => {
    mocks.projects.projects = [project('a'), project('b')];
  });

  it('treats a press that moves 5px or less as a click', () => {
    render(<ProjectList />);

    pressMoveRelease(card('a'), 5);

    expect(mocks.dragStarts).toEqual([]);
    expect(mocks.clicked).toEqual(['a']);
  });

  it('starts a drag once the pointer moves past 5px, and swallows the click', () => {
    render(<ProjectList />);

    pressMoveRelease(card('a'), 6);

    expect(mocks.dragStarts).toEqual(['a']);
    expect(mocks.clicked).toEqual([]);
  });

  it('can be dragged from anywhere on the card', () => {
    render(<ProjectList />);

    pressMoveRelease(screen.getByText('inner-b'), 20);

    expect(mocks.dragStarts).toEqual(['b']);
  });

  it("does not drag when the press is in the card's menu", () => {
    render(<ProjectList />);

    pressMoveRelease(screen.getByText('menu-a'), 20);

    expect(mocks.dragStarts).toEqual([]);
  });
});

describe('ProjectList dragging with the keyboard', () => {
  const space = (el: Element) =>
    fireEvent.keyDown(el, { code: 'Space', key: ' ' });

  beforeEach(() => {
    mocks.projects.projects = [project('a'), project('b')];
  });

  afterEach(() => {
    // Cancel any keyboard drag so it doesn't outlive the test.
    fireEvent.keyDown(document, { code: 'Escape', key: 'Escape' });
  });

  it('picks up a focused card with Space', () => {
    render(<ProjectList />);
    const target = screen.getAllByTestId('project-card')[1];

    target.focus();
    space(target);

    expect(mocks.dragStarts).toEqual(['b']);
  });

  it('leaves Space on a button inside the card to the button', () => {
    render(<ProjectList />);

    space(screen.getByText('inner-a'));

    expect(mocks.dragStarts).toEqual([]);
  });

  it("leaves keys in the card's menu to the menu", () => {
    render(<ProjectList />);

    space(screen.getByText('menu-a'));
    fireEvent.keyDown(screen.getByText('menu-a'), {
      code: 'Enter',
      key: 'Enter',
    });

    expect(mocks.dragStarts).toEqual([]);
  });
});
