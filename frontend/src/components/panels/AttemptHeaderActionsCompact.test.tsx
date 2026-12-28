import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { makeTask } from '@/test/fixtures';
import { useTurnCollapseStore } from '@/stores/useTurnCollapseStore';
import type { WorkspaceWithSession } from '@/types/attempt';
import type { LayoutMode } from '../layout/TasksLayout';

// The phone header's single menu, wired for real: the header actions, the
// actions dropdown, the Radix menu and the collapse store all run. Only the
// things menu items reach out to (network, dialogs, clipboard) are replaced.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('posthog-js/react', () => ({ usePostHog: () => undefined }));
vi.mock('react-router-dom', () => ({ useNavigate: () => vi.fn() }));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'project-1' }),
}));
vi.mock('@/hooks/useOpenInEditor', () => ({ useOpenInEditor: () => vi.fn() }));
vi.mock('@/hooks/useEditorEnabled', () => ({ useEditorEnabled: () => true }));
vi.mock('@/lib/openTaskForm', () => ({ openTaskForm: vi.fn() }));

const reorder = vi.hoisted(() => vi.fn());
vi.mock('@/lib/api', () => ({ tasksApi: { reorder } }));

const writeClipboard = vi.hoisted(() => vi.fn());
vi.mock('@/vscode/bridge', () => ({ writeClipboardViaBridge: writeClipboard }));

const dialog = vi.hoisted(() => () => ({ show: vi.fn() }));
vi.mock('@/components/dialogs/tasks/DeleteTaskConfirmationDialog', () => ({
  DeleteTaskConfirmationDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/ViewProcessesDialog', () => ({
  ViewProcessesDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/ViewRelatedTasksDialog', () => ({
  ViewRelatedTasksDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/CreateAttemptDialog', () => ({
  CreateAttemptDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/GitActionsDialog', () => ({
  GitActionsDialog: dialog(),
}));
vi.mock('@/components/dialogs/tasks/EditBranchNameDialog', () => ({
  EditBranchNameDialog: dialog(),
}));
const openFileDialog = vi.hoisted(() => ({ show: vi.fn() }));
vi.mock('@/components/dialogs/tasks/OpenFileDialog', () => ({
  OpenFileDialog: openFileDialog,
}));

const scroll = vi.hoisted(() => ({
  value: null as { scrollToBottom: () => void } | null,
}));
vi.mock('@/contexts/ConversationScrollContext', () => ({
  useConversationScroll: () => scroll.value,
}));

import { AttemptHeaderActions } from './AttemptHeaderActions';
import { TaskPanelHeaderActions } from './TaskPanelHeaderActions';

const store = () => useTurnCollapseStore.getState();
const task = makeTask({ id: 't1', status: 'inreview' });
const attempt = {
  id: 'attempt-1',
  branch: 'vk/1234-fix',
  container_ref: '/var/tmp/worktrees/1234-fix',
  session: { id: 'session-1' },
} as WorkspaceWithSession;

const renderHeader = (
  props: {
    attempt?: WorkspaceWithSession | null;
    mode?: LayoutMode;
    onModeChange?: (mode: LayoutMode) => void;
    onClose?: () => void;
  } = {}
) =>
  render(
    <AttemptHeaderActions
      compact
      task={task}
      attempt={'attempt' in props ? props.attempt : attempt}
      mode={props.mode}
      onModeChange={props.onModeChange}
      onClose={props.onClose ?? (() => {})}
    />
  );

const openMenu = () => {
  fireEvent.keyDown(screen.getByRole('button', { name: 'Actions' }), {
    key: 'Enter',
  });
  return screen.getByRole('menu');
};
const item = (menu: HTMLElement, name: string) =>
  within(menu).queryByRole('menuitem', { name });
const choose = (name: string) => {
  const menu = openMenu();
  fireEvent.click(item(menu, name)!);
};

const COLLAPSE = 'attemptHeaderActions.collapseAll';
const EXPAND = 'attemptHeaderActions.expandAll';

beforeEach(() => {
  scroll.value = { scrollToBottom: vi.fn() };
  writeClipboard.mockReset();
  writeClipboard.mockResolvedValue(true);
  reorder.mockReset();
  reorder.mockResolvedValue({});
  act(() => store().reset('attempt-1'));
});

afterEach(cleanup);

describe('AttemptHeaderActions, compact', () => {
  it('is a single button: no icon row, no close, no scroll-to-bottom', () => {
    act(() =>
      store().describe('attempt-1', { hasTurns: true, lastTurnKey: 'u2' })
    );
    renderHeader({ mode: null, onModeChange: () => {} });

    expect(
      screen.getAllByRole('button').map((b) => b.getAttribute('aria-label'))
    ).toEqual(['Actions']);
  });

  it('gives the menu button a finger-sized target', () => {
    renderHeader();
    const button = screen.getByRole('button', { name: 'Actions' });
    expect(button.className).toContain('h-11');
    expect(button.className).toContain('w-11');
  });

  it('puts the view controls first in the menu, then attempt and task actions', () => {
    act(() =>
      store().describe('attempt-1', { hasTurns: true, lastTurnKey: 'u2' })
    );
    renderHeader({ mode: null, onModeChange: () => {} });

    const names = within(openMenu())
      .getAllByRole('menuitem')
      .map((el) => el.textContent);

    expect(names.slice(0, 6)).toEqual([
      COLLAPSE,
      EXPAND,
      'attemptHeaderActions.showDiffs',
      'attemptHeaderActions.copyBranchName',
      'attemptHeaderActions.openFile',
      'attemptHeaderActions.copyWorktreePath',
    ]);
    expect(names).toContain('actionsMenu.openInIde');
    expect(names).toContain('common:buttons.edit');
    expect(names.slice(-4)).toEqual([
      'To Do',
      'In Progress',
      'Done',
      'Cancelled',
    ]);
  });

  it('opens the quick-open dialog for the attempt from the menu', () => {
    openFileDialog.show.mockReset();
    renderHeader();
    choose('attemptHeaderActions.openFile');
    expect(openFileDialog.show).toHaveBeenCalledWith({
      attemptId: expect.any(String),
    });
  });

  it('collapses and expands every turn from the menu', () => {
    act(() =>
      store().describe('attempt-1', { hasTurns: true, lastTurnKey: 'u2' })
    );
    renderHeader();

    choose(COLLAPSE);
    expect(store().collapseOlder).toBe(true);
    expect(store().overrides).toEqual({ u2: true });

    choose(EXPAND);
    expect(store().collapseOlder).toBe(false);
    expect(store().overrides).toEqual({});
  });

  it('offers no collapse controls for a conversation with nothing to hide', () => {
    renderHeader();
    const menu = openMenu();
    expect(item(menu, COLLAPSE)).toBeNull();
    expect(item(menu, EXPAND)).toBeNull();
  });

  it('opens the diffs from the menu', () => {
    const onModeChange = vi.fn();
    renderHeader({ mode: null, onModeChange });

    choose('attemptHeaderActions.showDiffs');

    expect(onModeChange).toHaveBeenCalledWith('diffs');
  });

  it('offers the way back when the diffs are showing', () => {
    const onModeChange = vi.fn();
    renderHeader({ mode: 'diffs', onModeChange });

    const menu = openMenu();
    expect(item(menu, 'attemptHeaderActions.showDiffs')).toBeNull();
    fireEvent.click(item(menu, 'attemptHeaderActions.hideDiffs')!);

    expect(onModeChange).toHaveBeenCalledWith(null);
  });

  it('offers no diffs entry when the view cannot be changed', () => {
    renderHeader();
    const menu = openMenu();
    expect(item(menu, 'attemptHeaderActions.showDiffs')).toBeNull();
    expect(item(menu, 'attemptHeaderActions.hideDiffs')).toBeNull();
  });

  it('copies the branch name', () => {
    renderHeader();
    choose('attemptHeaderActions.copyBranchName');
    expect(writeClipboard).toHaveBeenCalledWith('vk/1234-fix');
  });

  it('copies the worktree path', () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });
    renderHeader();

    choose('attemptHeaderActions.copyWorktreePath');

    expect(writeText).toHaveBeenCalledWith('/var/tmp/worktrees/1234-fix');
  });

  it('survives copying the path where the clipboard is unavailable', () => {
    // Plain http on a LAN address: navigator.clipboard is undefined there.
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: undefined,
    });
    const warned = vi.spyOn(console, 'warn').mockImplementation(() => {});
    renderHeader();

    expect(() => choose('attemptHeaderActions.copyWorktreePath')).not.toThrow();
    expect(warned).toHaveBeenCalled();
  });

  it('leaves out the copy entries while the attempt is still loading', () => {
    renderHeader({ attempt: null });
    const menu = openMenu();
    expect(item(menu, 'attemptHeaderActions.copyBranchName')).toBeNull();
    expect(item(menu, 'attemptHeaderActions.copyWorktreePath')).toBeNull();
    // The task can still be acted on.
    expect(item(menu, 'common:buttons.edit')).not.toBeNull();
  });

  it('moves the task from the same menu', () => {
    renderHeader();
    choose('Done');
    expect(reorder).toHaveBeenCalledWith('t1', {
      status: 'done',
      above_task_id: null,
      below_task_id: null,
    });
  });
});

describe('AttemptHeaderActions, full size', () => {
  it('still shows the icon row and close button', () => {
    const onClose = vi.fn();
    render(
      <AttemptHeaderActions
        task={task}
        attempt={attempt}
        mode={null}
        onModeChange={() => {}}
        onClose={onClose}
      />
    );

    expect(
      screen.queryByRole('button', { name: 'Scroll to bottom' })
    ).not.toBeNull();
    expect(
      screen.queryByRole('button', { name: 'Copy worktree path' })
    ).not.toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe('TaskPanelHeaderActions', () => {
  it('shows the menu and a close button at full size', () => {
    const onClose = vi.fn();
    render(<TaskPanelHeaderActions task={task} onClose={onClose} />);

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));

    expect(onClose).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('button', { name: 'Actions' })).not.toBeNull();
  });

  it('is just the menu when compact', () => {
    render(<TaskPanelHeaderActions task={task} onClose={() => {}} compact />);

    expect(screen.queryByRole('button', { name: 'Close' })).toBeNull();
    const menu = screen.getByRole('button', { name: 'Actions' });
    expect(menu.className).toContain('h-11');
  });

  it('offers task actions but no attempt ones', () => {
    render(<TaskPanelHeaderActions task={task} onClose={() => {}} compact />);
    const menu = openMenu();
    expect(item(menu, 'common:buttons.edit')).not.toBeNull();
    expect(item(menu, 'actionsMenu.openInIde')).toBeNull();
  });
});
