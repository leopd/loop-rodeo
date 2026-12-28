import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { makeTask } from '@/test/fixtures';
import type { WorkspaceWithSession } from '@/types/attempt';

const h = vi.hoisted(() => ({
  attempts: {
    data: [] as unknown[],
    isLoading: false,
    isError: false,
  },
  parent: { data: undefined as unknown, isLoading: false },
  parentRequested: vi.fn(),
  navigate: vi.fn(),
  config: null as null | { beta_workspaces: boolean },
  projectId: 'project-1' as string | undefined,
  createAttempt: vi.fn(),
}));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: { count?: number }) =>
      opts?.count === undefined ? key : `${key}:${opts.count}`,
  }),
}));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: h.projectId }),
}));
vi.mock('@/hooks/useTaskAttempts', () => ({
  useTaskAttemptsWithSessions: () => h.attempts,
}));
vi.mock('@/hooks/useTaskAttempt', () => ({
  useTaskAttemptWithSession: (id?: string) => {
    h.parentRequested(id);
    return h.parent;
  },
}));
vi.mock('@/hooks', () => ({ useNavigateWithSearch: () => h.navigate }));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ config: h.config }),
}));
vi.mock('@/components/dialogs/tasks/CreateAttemptDialog', () => ({
  CreateAttemptDialog: { show: h.createAttempt },
}));

import TaskPanel from './TaskPanel';

beforeEach(() => {
  h.attempts = { data: [], isLoading: false, isError: false };
  h.parent = { data: undefined, isLoading: false };
  h.config = null;
  h.projectId = 'project-1';
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const attempt = (
  id: string,
  created_at: string,
  overrides: Partial<WorkspaceWithSession> = {}
) =>
  ({
    id,
    task_id: 'task-1',
    branch: `vk/${id}`,
    created_at,
    session: { id: `s-${id}`, executor: 'CLAUDE_CODE' },
    ...overrides,
  }) as WorkspaceWithSession;

/** The clickable attempt rows, in order. */
const rows = () =>
  screen.queryAllByRole('button').filter((b) => b.tagName === 'TR');

describe('TaskPanel', () => {
  it('shows the full status summary, with links, above the prompt', async () => {
    const pr = 'https://github.com/org/repo/pull/12';
    const { container } = render(
      <TaskPanel
        task={makeTask({
          description: 'The original prompt',
          status_summary: `PR open: [#12](${pr})\n\nCI green, awaiting review.`,
        })}
      />
    );

    await waitFor(() => {
      const link = container.querySelector(`a[href="${pr}"]`);
      expect(link?.textContent).toBe('#12');
    });
    const text = container.textContent!;
    expect(text).toContain('taskPanel.statusSummary');
    expect(text).toContain('CI green, awaiting review.');
    expect(text.indexOf('CI green')).toBeLessThan(
      text.indexOf('The original prompt')
    );
  });

  it('has no status section until an agent sets one', () => {
    render(<TaskPanel task={makeTask({ description: 'The prompt' })} />);

    expect(screen.queryByText('taskPanel.statusSummary')).toBeNull();
  });
});

describe('TaskPanel attempts', () => {
  it('asks for a task when none is selected', () => {
    render(<TaskPanel task={null} />);
    expect(screen.getByText('taskPanel.noTaskSelected')).toBeTruthy();
  });

  it('lists attempts newest first with executor and branch', () => {
    h.attempts.data = [
      attempt('old', '2026-01-01T00:00:00Z'),
      attempt('new', '2026-03-01T00:00:00Z', { session: undefined }),
    ];
    render(<TaskPanel task={makeTask()} />);
    expect(screen.getByText('taskPanel.attemptsCount:2')).toBeTruthy();
    expect(rows().map((r) => r.textContent?.slice(0, 20))).toEqual([
      expect.stringContaining('Base Agentvk/new'),
      expect.stringContaining('CLAUDE_CODEvk/old'),
    ]);
  });

  it('shows an em dash for an attempt with no branch', () => {
    h.attempts.data = [attempt('a', '2026-01-01T00:00:00Z', { branch: '' })];
    render(<TaskPanel task={makeTask()} />);
    expect(rows()[0].textContent).toContain('—');
  });

  it('says so when there are no attempts', () => {
    render(<TaskPanel task={makeTask()} />);
    expect(screen.getByText('taskPanel.noAttempts')).toBeTruthy();
  });

  it('shows loading and error states for the attempt list', () => {
    h.attempts.isLoading = true;
    render(<TaskPanel task={makeTask()} />);
    expect(screen.getByText('taskPanel.loadingAttempts')).toBeTruthy();
    cleanup();

    h.attempts = { data: [], isLoading: false, isError: true };
    render(<TaskPanel task={makeTask()} />);
    expect(screen.getByText('taskPanel.errorLoadingAttempts')).toBeTruthy();
  });

  it('opens an attempt in the classic UI when clicked', () => {
    h.attempts.data = [attempt('a1', '2026-01-01T00:00:00Z')];
    render(<TaskPanel task={makeTask({ id: 'task-1' })} />);
    fireEvent.click(rows()[0]);
    expect(h.navigate).toHaveBeenCalledWith(
      '/local-projects/project-1/tasks/task-1/attempts/a1'
    );
  });

  it('opens an attempt in the workspaces UI when that beta is on', () => {
    h.config = { beta_workspaces: true };
    h.attempts.data = [attempt('a1', '2026-01-01T00:00:00Z')];
    render(<TaskPanel task={makeTask()} />);
    fireEvent.click(rows()[0]);
    expect(h.navigate).toHaveBeenCalledWith('/workspaces/a1');
  });

  it('does not navigate without a project', () => {
    h.projectId = undefined;
    h.attempts.data = [attempt('a1', '2026-01-01T00:00:00Z')];
    render(<TaskPanel task={makeTask()} />);
    fireEvent.click(rows()[0]);
    expect(h.navigate).not.toHaveBeenCalled();
  });

  it('starts a new attempt from the + button', () => {
    render(<TaskPanel task={makeTask({ id: 'task-9' })} />);
    const plus = document.querySelector('svg.lucide-plus')!.closest('button')!;
    fireEvent.click(plus);
    expect(h.createAttempt).toHaveBeenCalledWith({ taskId: 'task-9' });
  });
});

describe('TaskPanel parent attempt', () => {
  it('has no parent table for a top-level task', () => {
    render(<TaskPanel task={makeTask()} />);
    expect(screen.queryByText('Parent Attempt')).toBeNull();
    expect(h.parentRequested).toHaveBeenCalledWith(undefined);
  });

  it('shows the parent attempt and opens it on click', () => {
    h.parent.data = attempt('parent-1', '2026-01-01T00:00:00Z', {
      task_id: 'parent-task',
    });
    render(<TaskPanel task={makeTask({ parent_workspace_id: 'parent-1' })} />);
    expect(h.parentRequested).toHaveBeenCalledWith('parent-1');
    expect(screen.getByText('Parent Attempt')).toBeTruthy();
    fireEvent.click(rows()[0]);
    expect(h.navigate).toHaveBeenCalledWith(
      '/local-projects/project-1/tasks/parent-task/attempts/parent-1'
    );
  });

  it('opens the parent in the workspaces UI when that beta is on', () => {
    h.config = { beta_workspaces: true };
    h.parent.data = attempt('parent-1', '2026-01-01T00:00:00Z');
    render(<TaskPanel task={makeTask({ parent_workspace_id: 'parent-1' })} />);
    fireEvent.click(rows()[0]);
    expect(h.navigate).toHaveBeenCalledWith('/workspaces/parent-1');
  });

  it('does not navigate to the parent without a project', () => {
    h.projectId = undefined;
    h.parent.data = attempt('parent-1', '2026-01-01T00:00:00Z');
    render(<TaskPanel task={makeTask({ parent_workspace_id: 'parent-1' })} />);
    fireEvent.click(rows()[0]);
    expect(h.navigate).not.toHaveBeenCalled();
  });
});
