import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  act,
  cleanup,
  fireEvent,
  screen,
  waitFor,
  within,
} from '@testing-library/react';
import { Route, Routes, useLocation } from 'react-router-dom';
import type { ReactNode } from 'react';
import type { TaskWithAttemptStatus, Workspace } from 'shared/types';
import { makeTask } from '@/test/fixtures';
import { renderWithProviders } from '@/test/render';
import { ApiError } from '@/lib/api';
import { ProjectTasks } from './ProjectTasks';

// ---- state the mocks read; reset in beforeEach ----------------------------

const state = vi.hoisted(() => ({
  tasks: [] as TaskWithAttemptStatus[],
  tasksLoading: false,
  streamError: null as string | null,
  projectError: null as Error | null,
  attempts: [] as { id: string; created_at: string }[],
  attemptsLoading: false,
  attempt: null as (Workspace & { session?: { id: string } }) | null,
  isPhone: false,
  isWide: true,
  gitError: null as string | null,
  searchQuery: '',
  config: {
    beta_workspaces: false,
    showcases: { seen_features: [] as string[] },
  },
  keyHandlers: {} as Record<string, () => void>,
  streamListeners: new Set<() => void>(),
}));

const spies = vi.hoisted(() => ({
  openTaskForm: vi.fn(),
  updateAndSaveConfig: vi.fn(),
  showShowcase: vi.fn(),
  layoutProps: vi.fn(),
  boardProps: vi.fn(),
  listProps: vi.fn(),
  useTaskAttemptWithSession: vi.fn(),
  getTask: vi.fn(),
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('posthog-js/react', () => ({ usePostHog: () => undefined }));
vi.mock('react-hotkeys-hook', () => ({
  useHotkeysContext: () => ({
    enableScope: vi.fn(),
    disableScope: vi.fn(),
    activeScopes: [],
  }),
}));
vi.mock('@/keyboard', () => {
  const hook = (name: string) => (handler: () => void) => {
    state.keyHandlers[name] = handler;
  };
  return {
    Scope: { KANBAN: 'kanban', FOLLOW_UP_READY: 'follow-up-ready' },
    useKeyCreate: hook('create'),
    useKeyExit: hook('exit'),
    useKeyFocusSearch: hook('focusSearch'),
    useKeyNavUp: hook('up'),
    useKeyNavDown: hook('down'),
    useKeyNavLeft: hook('left'),
    useKeyNavRight: hook('right'),
    useKeyOpenDetails: hook('openDetails'),
    useKeyDeleteTask: hook('deleteTask'),
    useKeyCycleViewBackward: hook('cycleBackward'),
  };
});

vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({
    projectId: 'p1',
    project: { id: 'p1', remote_project_id: null },
    isLoading: false,
    error: state.projectError,
  }),
}));
vi.mock('@/contexts/SearchContext', () => ({
  useSearch: () => ({ query: state.searchQuery, focusInput: vi.fn() }),
}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({
    config: state.config,
    updateAndSaveConfig: spies.updateAndSaveConfig,
    loading: false,
  }),
}));
vi.mock('@/stores/useOrganizationStore', () => ({
  useSelectedOrgId: () => null,
}));
vi.mock('@/hooks/useProjectTasks', async () => {
  const { useEffect, useState } =
    await vi.importActual<typeof import('react')>('react');
  return {
    useProjectTasks: () => {
      // `streamTasks` stands in for the websocket delivering a change.
      const [, setVersion] = useState(0);
      useEffect(() => {
        const bump = () => setVersion((v) => v + 1);
        state.streamListeners.add(bump);
        return () => {
          state.streamListeners.delete(bump);
        };
      }, []);
      return {
        tasks: state.tasks,
        tasksById: Object.fromEntries(state.tasks.map((t) => [t.id, t])),
        isLoading: state.tasksLoading,
        error: state.streamError,
      };
    },
  };
});

function streamTasks(tasks: TaskWithAttemptStatus[]) {
  state.tasks = tasks;
  act(() => state.streamListeners.forEach((bump) => bump()));
}
vi.mock('@/hooks/useTaskAttempts', () => ({
  useTaskAttempts: () => ({
    data: state.attempts,
    isLoading: state.attemptsLoading,
  }),
}));
vi.mock('@/hooks/useTaskAttempt', () => ({
  useTaskAttemptWithSession: (id?: string) => {
    spies.useTaskAttemptWithSession(id);
    return { data: id ? (state.attempt ?? undefined) : undefined };
  },
}));
vi.mock('@/hooks/useMediaQuery', () => ({
  useMediaQuery: () => state.isWide,
}));
vi.mock('@/hooks/useIsPhone', () => ({ useIsPhone: () => state.isPhone }));
vi.mock('@/hooks', () => ({
  useBranchStatus: () => ({ data: undefined, error: null }),
  useAttemptExecution: () => ({ isAttemptRunning: false }),
}));

vi.mock('@/lib/openTaskForm', () => ({ openTaskForm: spies.openTaskForm }));
vi.mock('@/lib/api', async () => {
  const actual = await vi.importActual<typeof import('@/lib/api')>('@/lib/api');
  return {
    ApiError: actual.ApiError,
    tasksApi: { reorder: vi.fn(), getById: spies.getTask },
  };
});
vi.mock('@/components/dialogs/global/FeatureShowcaseDialog', () => ({
  FeatureShowcaseDialog: {
    show: (...args: unknown[]) => {
      spies.showShowcase(...args);
      return Promise.resolve();
    },
    hide: vi.fn(),
  },
}));

// Providers the attempt area needs: pass children straight through.
const { passthrough } = vi.hoisted(() => ({
  passthrough: ({ children }: { children?: unknown }) => children,
}));
vi.mock('@/contexts/ExecutionProcessesContext', () => ({
  ExecutionProcessesProvider: passthrough,
}));
vi.mock('@/contexts/ClickedElementsProvider', () => ({
  ClickedElementsProvider: passthrough,
}));
vi.mock('@/contexts/ReviewProvider', () => ({ ReviewProvider: passthrough }));
vi.mock('@/contexts/ConversationScrollContext', () => ({
  ConversationScrollProvider: passthrough,
}));
vi.mock('@/contexts/GitOperationsContext', () => ({
  GitOperationsProvider: passthrough,
  useGitOperationsError: () => ({ error: state.gitError }),
}));

// The layout and the panels are stubs: this test is about which of them the
// page chooses and what it hands them.
vi.mock('@/components/layout/TasksLayout', () => ({
  TasksLayout: (props: {
    kanban: ReactNode;
    attempt: ReactNode;
    aux: ReactNode;
    rightHeader: ReactNode;
    isPanelOpen: boolean;
    mode: string | null;
  }) => {
    spies.layoutProps(props);
    return (
      <div data-testid="layout" data-panel-open={String(props.isPanelOpen)}>
        <div data-testid="kanban">{props.kanban}</div>
        <div data-testid="header">{props.rightHeader}</div>
        <div data-testid="attempt">{props.attempt}</div>
        <div data-testid="aux">{props.aux}</div>
      </div>
    );
  },
}));
vi.mock('@/components/tasks/TaskKanbanBoard', () => ({
  default: (props: {
    columns: Record<string, TaskWithAttemptStatus[]>;
    onViewTaskDetails: (t: TaskWithAttemptStatus) => void;
    selectedTaskId?: string;
  }) => {
    spies.boardProps(props);
    return (
      <div data-testid="board">
        {Object.values(props.columns)
          .flat()
          .map((t) => (
            <button key={t.id} onClick={() => props.onViewTaskDetails(t)}>
              {t.title}
            </button>
          ))}
      </div>
    );
  },
}));
vi.mock('@/components/tasks/TaskStatusList', () => ({
  default: (props: unknown) => {
    spies.listProps(props);
    return <div data-testid="status-list" />;
  },
}));
vi.mock('@/components/panels/TaskPanel', () => ({
  default: ({ task }: { task: TaskWithAttemptStatus }) => (
    <div data-testid="task-panel">{task.title}</div>
  ),
}));
vi.mock('@/components/panels/TaskAttemptPanel', () => ({
  default: ({ attempt }: { attempt?: Workspace }) => (
    <div data-testid="attempt-panel">{attempt?.id ?? 'loading'}</div>
  ),
}));
vi.mock('@/components/panels/PreviewPanel', () => ({
  PreviewPanel: () => <div data-testid="preview-panel" />,
}));
vi.mock('@/components/panels/DiffsPanel', () => ({
  DiffsPanel: () => <div data-testid="diffs-panel" />,
}));
vi.mock('@/components/tasks/TodoPanel', () => ({ default: () => null }));
vi.mock('@/components/panels/AttemptHeaderActions', () => ({
  AttemptHeaderActions: () => null,
}));
vi.mock('@/components/panels/TaskPanelHeaderActions', () => ({
  TaskPanelHeaderActions: () => null,
}));
vi.mock('@/components/panels/CopyBranchNameButton', () => ({
  CopyBranchNameButton: () => null,
}));
vi.mock('@/components/panels/PhoneTaskHeader', () => ({
  PhoneTaskHeader: ({ title }: { title: string }) => (
    <div data-testid="phone-header">{title}</div>
  ),
}));
vi.mock('@/components/panels/ScrollToBottomButton', () => ({
  ScrollToBottomButton: () => null,
}));

// ---- helpers --------------------------------------------------------------

let location = '';
function LocationProbe() {
  const loc = useLocation();
  location = loc.pathname + loc.search;
  return null;
}

const ROUTES = {
  board: '/local-projects/:projectId/tasks',
  task: '/local-projects/:projectId/tasks/:taskId',
  attempt: '/local-projects/:projectId/tasks/:taskId/attempts/:attemptId',
};

/** The page under the app's three real routes, plus the location probe. */
function routedPage() {
  return (
    <>
      <Routes>
        {Object.values(ROUTES).map((path) => (
          <Route key={path} path={path} element={<ProjectTasks />} />
        ))}
        <Route path="*" element={null} />
      </Routes>
      <LocationProbe />
    </>
  );
}

/** Render the page at `route`. */
function renderAt(route: string) {
  return renderWithProviders(routedPage(), { route });
}

function makeAttempt(overrides: Partial<Workspace> = {}): Workspace {
  return {
    id: 'att-1',
    task_id: 't1',
    container_ref: null,
    branch: 'vk/att1-fix-login',
    agent_working_dir: null,
    setup_completed_at: null,
    created_at: '2026-01-01T00:00:00Z',
    updated_at: '2026-01-01T00:00:00Z',
    archived: false,
    pinned: false,
    name: null,
    ...overrides,
  };
}

beforeEach(() => {
  state.tasks = [
    makeTask({ id: 't1', title: 'Fix login', status: 'todo', position: 0 }),
    makeTask({ id: 't2', title: 'Add tests', status: 'todo', position: 1 }),
    makeTask({ id: 't3', title: 'Review PR', status: 'inreview' }),
  ];
  state.tasksLoading = false;
  state.streamError = null;
  state.projectError = null;
  state.attempts = [];
  state.attemptsLoading = false;
  state.attempt = null;
  state.isPhone = false;
  state.isWide = true;
  state.gitError = null;
  state.searchQuery = '';
  state.config = {
    beta_workspaces: false,
    showcases: { seen_features: ['task-panel-onboarding'] },
  };
  state.keyHandlers = {};
  location = '';
  Object.values(spies).forEach((s) => s.mockReset());
  spies.updateAndSaveConfig.mockResolvedValue(true);
});
afterEach(cleanup);

// ---- tests ----------------------------------------------------------------

describe('ProjectTasks: the board', () => {
  it('shows the kanban board with the panel closed', () => {
    renderAt('/local-projects/p1/tasks');

    expect(screen.getByTestId('board')).toBeTruthy();
    expect(screen.getByTestId('layout').dataset.panelOpen).toBe('false');
    const { columns } = spies.boardProps.mock.calls.at(-1)![0];
    expect(columns.todo.map((t: TaskWithAttemptStatus) => t.id)).toEqual([
      't1',
      't2',
    ]);
    expect(columns.inreview.map((t: TaskWithAttemptStatus) => t.id)).toEqual([
      't3',
    ]);
  });

  it('shows the single-column list on a phone instead of the board', () => {
    state.isPhone = true;
    renderAt('/local-projects/p1/tasks');

    expect(screen.queryByTestId('board')).toBeNull();
    expect(screen.getByTestId('status-list')).toBeTruthy();
  });

  it('offers to create the first task when the project has none', () => {
    state.tasks = [];
    renderAt('/local-projects/p1/tasks');

    expect(screen.getByText('empty.noTasks')).toBeTruthy();
    fireEvent.click(screen.getByText('empty.createFirst'));
    expect(spies.openTaskForm).toHaveBeenCalledWith({
      mode: 'create',
      projectId: 'p1',
    });
  });

  it('says so when the search hides every task', () => {
    state.searchQuery = 'nothing matches this';
    renderAt('/local-projects/p1/tasks');

    expect(screen.getByText('empty.noSearchResults')).toBeTruthy();
    expect(screen.queryByTestId('board')).toBeNull();
  });

  it('shows a reconnecting banner when the task stream fails', () => {
    state.streamError = 'socket closed';
    renderAt('/local-projects/p1/tasks');

    expect(screen.getByText('common:states.reconnecting')).toBeTruthy();
    expect(screen.getByText('socket closed')).toBeTruthy();
    // The board is still shown from what was already loaded.
    expect(screen.getByTestId('board')).toBeTruthy();
  });

  it('shows the error instead of the board when the project fails to load', () => {
    state.projectError = new Error('Project not found');
    renderAt('/local-projects/p1/tasks');

    expect(screen.getByText('Project not found')).toBeTruthy();
    expect(screen.queryByTestId('layout')).toBeNull();
  });

  it('opens a clicked task on its latest attempt', () => {
    state.attempts = [{ id: 'att-9', created_at: '2026-01-01T00:00:00Z' }];
    renderAt('/local-projects/p1/tasks?q=1');

    fireEvent.click(screen.getByText('Add tests'));
    // Via /attempts/latest, which resolves to the newest attempt; the search
    // string is carried along.
    expect(location).toBe('/local-projects/p1/tasks/t2/attempts/att-9?q=1');
  });

  it('creates a task from the keyboard', () => {
    renderAt('/local-projects/p1/tasks');
    act(() => state.keyHandlers.create());
    expect(spies.openTaskForm).toHaveBeenCalledWith({
      mode: 'create',
      projectId: 'p1',
    });
  });
});

describe('ProjectTasks: keyboard navigation', () => {
  // With no attempts, "latest" resolves to the task view.
  it('selects the first task when nothing is open', () => {
    renderAt('/local-projects/p1/tasks');
    act(() => state.keyHandlers.down());
    expect(location).toBe('/local-projects/p1/tasks/t1');
  });

  it('moves down the column and across to the next non-empty one', () => {
    renderAt('/local-projects/p1/tasks/t1');
    act(() => state.keyHandlers.down());
    expect(location).toBe('/local-projects/p1/tasks/t2');

    cleanup();
    renderAt('/local-projects/p1/tasks/t1');
    act(() => state.keyHandlers.right());
    expect(location).toBe('/local-projects/p1/tasks/t3');
  });

  it('closes the panel on Escape, and leaves the project from the board', () => {
    renderAt('/local-projects/p1/tasks/t1');
    act(() => state.keyHandlers.exit());
    expect(location).toBe('/local-projects/p1/tasks');

    cleanup();
    renderAt('/local-projects/p1/tasks');
    act(() => state.keyHandlers.exit());
    expect(location).toBe('/local-projects');
  });
});

describe('ProjectTasks: task and attempt routes', () => {
  it('shows the task panel for a task URL', () => {
    renderAt('/local-projects/p1/tasks/t1');

    expect(screen.getByTestId('layout').dataset.panelOpen).toBe('true');
    expect(screen.getByTestId('task-panel').textContent).toBe('Fix login');
    expect(screen.queryByTestId('attempt-panel')).toBeNull();
  });

  it('goes back to the board when the server says the task does not exist', async () => {
    spies.getTask.mockRejectedValue(new ApiError('Not found.', 404));
    renderAt('/local-projects/p1/tasks/gone');
    await waitFor(() => expect(location).toBe('/local-projects/p1/tasks'));
    expect(spies.getTask).toHaveBeenCalledWith('gone');
  });

  // Creating a task navigates to it as soon as the POST returns; the task
  // stream's "added" message can come later. Redirecting then sent the user
  // back to the board (seen on phones under load).
  it('waits for a task the server has but the stream has not delivered yet', async () => {
    spies.getTask.mockResolvedValue(makeTask({ id: 'new' }));
    renderAt('/local-projects/p1/tasks/new');
    await waitFor(() => expect(spies.getTask).toHaveBeenCalledWith('new'));
    await act(async () => {});
    expect(location).toBe('/local-projects/p1/tasks/new');

    // The stream catches up; the panel opens on the new task.
    streamTasks([...state.tasks, makeTask({ id: 'new', title: 'Brand new' })]);
    expect(screen.getByTestId('task-panel').textContent).toBe('Brand new');
    expect(location).toBe('/local-projects/p1/tasks/new');
  });

  it('stays put when the server answers with an error other than 404', async () => {
    spies.getTask.mockRejectedValue(new ApiError('Internal error', 500));
    renderAt('/local-projects/p1/tasks/unknown');
    await waitFor(() => expect(spies.getTask).toHaveBeenCalled());
    await act(async () => {});
    expect(location).toBe('/local-projects/p1/tasks/unknown');
  });

  it('does not ask the server about a task the board already has', () => {
    renderAt('/local-projects/p1/tasks/t1');
    expect(spies.getTask).not.toHaveBeenCalled();
  });

  it('waits for the task list before deciding a task is gone', async () => {
    state.tasks = [];
    state.tasksLoading = true;
    renderAt('/local-projects/p1/tasks/t1');
    await act(async () => {});
    await act(async () => {});
    expect(spies.getTask).not.toHaveBeenCalled();
    expect(location).toBe('/local-projects/p1/tasks/t1');
  });

  it('resolves "latest" to the newest attempt', () => {
    state.attempts = [
      { id: 'old', created_at: '2026-01-01T00:00:00Z' },
      { id: 'new', created_at: '2026-02-01T00:00:00Z' },
    ];
    renderAt('/local-projects/p1/tasks/t1/attempts/latest?view=diffs');
    expect(location).toBe(
      '/local-projects/p1/tasks/t1/attempts/new?view=diffs'
    );
  });

  it('resolves "latest" to the task view when there are no attempts', () => {
    renderAt('/local-projects/p1/tasks/t1/attempts/latest');
    expect(location).toBe('/local-projects/p1/tasks/t1');
  });

  it('does not resolve "latest" while attempts are still loading', () => {
    state.attemptsLoading = true;
    renderAt('/local-projects/p1/tasks/t1/attempts/latest');
    expect(location).toBe('/local-projects/p1/tasks/t1/attempts/latest');
    // And never asks for an attempt literally called "latest".
    expect(spies.useTaskAttemptWithSession).not.toHaveBeenCalledWith('latest');
  });

  it('shows the attempt panel and its branch for an attempt URL', () => {
    state.attempt = makeAttempt();
    renderAt('/local-projects/p1/tasks/t1/attempts/att-1');

    expect(screen.getByTestId('attempt-panel').textContent).toBe('att-1');
    expect(screen.getByTestId('header').textContent).toContain(
      'vk/att1-fix-login'
    );
    // Clicking the task in the breadcrumb goes to the task view.
    fireEvent.click(
      within(screen.getByTestId('header')).getByText('Fix login')
    );
    expect(location).toBe('/local-projects/p1/tasks/t1');
  });

  it('uses the compact phone header on a phone', () => {
    state.isPhone = true;
    state.attempt = makeAttempt();
    renderAt('/local-projects/p1/tasks/t1/attempts/att-1');
    expect(screen.getByTestId('phone-header').textContent).toBe('Fix login');
  });
});

describe('ProjectTasks: side views', () => {
  beforeEach(() => {
    state.attempt = makeAttempt();
  });

  it('shows the diffs view from the URL', () => {
    renderAt('/local-projects/p1/tasks/t1/attempts/att-1?view=diffs');
    expect(screen.getByTestId('diffs-panel')).toBeTruthy();
    expect(spies.layoutProps.mock.calls.at(-1)![0].mode).toBe('diffs');
  });

  it('rewrites the old view=logs links to view=diffs', () => {
    renderAt('/local-projects/p1/tasks/t1/attempts/att-1?view=logs');
    expect(location).toBe(
      '/local-projects/p1/tasks/t1/attempts/att-1?view=diffs'
    );
  });

  it('drops the view for a task with no attempt open', () => {
    // A leftover ?view=diffs (e.g. after following the title link out of the
    // diffs) would otherwise leave the single-panel layout showing nothing.
    renderAt('/local-projects/p1/tasks/t1?view=diffs');
    expect(spies.layoutProps.mock.calls.at(-1)![0].mode).toBeNull();
    expect(screen.getByTestId('task-panel')).toBeTruthy();
  });

  it('shows a git error beside the diffs when only one panel fits', () => {
    state.isWide = false;
    state.gitError = 'Rebase failed: worktree is dirty';
    renderAt('/local-projects/p1/tasks/t1/attempts/att-1?view=diffs');

    expect(screen.getByTestId('aux').textContent).toContain(
      'Rebase failed: worktree is dirty'
    );
  });

  it('shows a git error once, with the conversation, on a wide screen', () => {
    state.gitError = 'Rebase failed: worktree is dirty';
    renderAt('/local-projects/p1/tasks/t1/attempts/att-1?view=diffs');

    expect(screen.getByTestId('aux').textContent).not.toContain(
      'Rebase failed'
    );
  });

  it('ignores an unknown view', () => {
    renderAt('/local-projects/p1/tasks/t1/attempts/att-1?view=bogus');
    expect(spies.layoutProps.mock.calls.at(-1)![0].mode).toBeNull();
    expect(screen.queryByTestId('diffs-panel')).toBeNull();
    expect(screen.queryByTestId('preview-panel')).toBeNull();
  });

  it('cycles conversation → preview → diffs with the keyboard', () => {
    renderAt('/local-projects/p1/tasks/t1/attempts/att-1');

    act(() => state.keyHandlers.openDetails());
    expect(location).toBe(
      '/local-projects/p1/tasks/t1/attempts/att-1?view=preview'
    );
    act(() => state.keyHandlers.openDetails());
    expect(location).toBe(
      '/local-projects/p1/tasks/t1/attempts/att-1?view=diffs'
    );
    act(() => state.keyHandlers.openDetails());
    expect(location).toBe('/local-projects/p1/tasks/t1/attempts/att-1');
    act(() => state.keyHandlers.cycleBackward());
    expect(location).toBe(
      '/local-projects/p1/tasks/t1/attempts/att-1?view=diffs'
    );
  });
});

describe('ProjectTasks: task panel showcase', () => {
  it('shows the showcase once, the first time a panel opens, and records it', async () => {
    state.config = { beta_workspaces: false, showcases: { seen_features: [] } };
    renderAt('/local-projects/p1/tasks/t1');

    expect(spies.showShowcase).toHaveBeenCalledTimes(1);
    await act(async () => {});
    expect(spies.updateAndSaveConfig).toHaveBeenCalledWith({
      showcases: { seen_features: ['task-panel-onboarding'] },
    });
  });

  it('does not show it on the board', () => {
    state.config = { beta_workspaces: false, showcases: { seen_features: [] } };
    renderAt('/local-projects/p1/tasks');
    expect(spies.showShowcase).not.toHaveBeenCalled();
  });
});
