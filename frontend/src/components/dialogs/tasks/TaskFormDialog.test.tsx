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
import type { RepoBranchConfig } from '@/hooks';
import type { ImageResponse } from 'shared/types';

const state = vi.hoisted(() => ({
  configs: [] as RepoBranchConfig[],
  executorProfile: { executor: 'CLAUDE_CODE', variant: null } as {
    executor: string;
    variant: string | null;
  } | null,
  taskImages: undefined as ImageResponse[] | undefined,
  keyHandlers: {} as Record<string, () => void>,
}));

const spies = vi.hoisted(() => ({
  createTask: vi.fn(),
  createAndStart: vi.fn(),
  updateTask: vi.fn(),
  upload: vi.fn(),
  uploadForTask: vi.fn(),
  useRepoBranchSelection: vi.fn(),
}));

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('react-hotkeys-hook', () => ({
  useHotkeysContext: () => ({ enableScope: vi.fn(), disableScope: vi.fn() }),
}));
vi.mock('@/keyboard', () => {
  // Keyed by name and scope: the inner Dialog registers its own Esc too.
  const hook =
    (name: string) => (handler: () => void, opts?: { scope?: string }) => {
      state.keyHandlers[`${name}:${opts?.scope}`] = handler;
    };
  return {
    Scope: { DIALOG: 'dialog', CONFIRMATION: 'confirmation' },
    useKeySubmitTask: hook('submit'),
    useKeySubmitTaskAlt: hook('submitAlt'),
    useKeyExit: hook('exit'),
    useKeySubmit: hook('dialogSubmit'),
  };
});
vi.mock('@/components/ui/select', () => import('@/test/SelectStub'));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({
    system: { config: { executor_profile: state.executorProfile } },
    profiles: {},
    loading: false,
  }),
}));

// Mutations call the caller's onSuccess, as react-query does on success.
const mutation = (spy: (vars: unknown) => unknown) => ({
  mutateAsync: async (vars: unknown, opts?: { onSuccess?: () => void }) => {
    await spy(vars);
    opts?.onSuccess?.();
  },
});
vi.mock('@/hooks', () => ({
  useTaskMutations: () => ({
    createTask: mutation(spies.createTask),
    createAndStart: mutation(spies.createAndStart),
    updateTask: mutation(spies.updateTask),
  }),
  useImageUpload: () => ({
    upload: spies.upload,
    uploadForTask: spies.uploadForTask,
  }),
  useTaskImages: () => ({ data: state.taskImages }),
  useProjectRepos: () => ({ data: [{ id: 'r1' }] }),
  useRepoBranchSelection: (opts: unknown) => {
    spies.useRepoBranchSelection(opts);
    return { configs: state.configs, isLoading: false };
  },
}));

// A textarea standing in for the rich-text editor, plus buttons for its
// paste and Shift+Cmd+Enter callbacks.
vi.mock('@/components/ui/wysiwyg', () => ({
  default: (props: {
    value: string;
    onChange: (v: string) => void;
    onPasteFiles: (files: File[]) => void;
    onShiftCmdEnter: () => void;
  }) => (
    <>
      <textarea
        aria-label="description"
        value={props.value}
        onChange={(e) => props.onChange(e.target.value)}
      />
      <button
        onClick={() =>
          props.onPasteFiles([new File(['x'], 'a.png', { type: 'image/png' })])
        }
      >
        paste image
      </button>
      <button onClick={props.onShiftCmdEnter}>shift cmd enter</button>
    </>
  ),
}));
vi.mock('@/components/tasks/BranchSelector', () => ({
  default: ({
    selectedBranch,
    onBranchSelect,
  }: {
    selectedBranch: string | null;
    onBranchSelect: (b: string) => void;
  }) => (
    <button onClick={() => onBranchSelect('feature')}>
      branch:{selectedBranch ?? 'none'}
    </button>
  ),
}));
vi.mock('@/components/tasks/RepoBranchSelector', () => ({
  default: ({
    configs,
    onBranchChange,
  }: {
    configs: RepoBranchConfig[];
    onBranchChange: (repoId: string, branch: string) => void;
  }) => (
    <>
      {configs.map((c) => (
        <button
          key={c.repoId}
          onClick={() => onBranchChange(c.repoId, `${c.repoId}-picked`)}
        >
          {c.repoId}:{c.targetBranch ?? 'none'}
        </button>
      ))}
    </>
  ),
}));
vi.mock('@/components/settings', () => ({
  ExecutorProfileSelector: ({
    onProfileSelect,
  }: {
    onProfileSelect: (p: { executor: string; variant: null }) => void;
  }) => (
    <button
      onClick={() => onProfileSelect({ executor: 'CODEX', variant: null })}
    >
      pick codex
    </button>
  ),
}));

import { TaskFormDialog, type TaskFormDialogProps } from './TaskFormDialog';

const repoConfig = (
  repoId: string,
  targetBranch: string | null
): RepoBranchConfig => ({
  repoId,
  repoDisplayName: repoId,
  targetBranch,
  branches: [],
});

const editTask = {
  id: 't1',
  project_id: 'p1',
  title: 'Old title',
  description: 'Old description',
  status: 'inprogress' as const,
  created_at: '',
  updated_at: '',
};

const show = async (
  props: TaskFormDialogProps = { mode: 'create', projectId: 'p1' }
) => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  await act(async () => {
    void TaskFormDialog.show(props);
  });
  return screen.findByPlaceholderText('taskFormDialog.titlePlaceholder');
};

const typeTitle = (value: string) =>
  fireEvent.change(
    screen.getByPlaceholderText('taskFormDialog.titlePlaceholder'),
    { target: { value } }
  );
const primary = (name = 'taskFormDialog.create') =>
  screen.getByRole('button', { name }) as HTMLButtonElement;
const autoStartSwitch = () =>
  screen.getByRole('switch', { name: 'taskFormDialog.startLabel' });
const isOpen = () =>
  screen.queryByPlaceholderText('taskFormDialog.titlePlaceholder') !== null;

beforeEach(() => {
  state.configs = [repoConfig('r1', 'main')];
  state.executorProfile = { executor: 'CLAUDE_CODE', variant: null };
  state.taskImages = undefined;
  state.keyHandlers = {};
  for (const spy of Object.values(spies)) spy.mockReset();
  spies.createTask.mockResolvedValue(undefined);
  spies.createAndStart.mockResolvedValue(undefined);
  spies.updateTask.mockResolvedValue(undefined);
});

afterEach(async () => {
  await act(async () => TaskFormDialog.remove());
  cleanup();
});

describe('TaskFormDialog: create', () => {
  it('needs a title before it can be submitted', async () => {
    await show();
    expect(primary().disabled).toBe(true);
    typeTitle('   ');
    expect(primary().disabled).toBe(true);
    typeTitle('Fix it');
    expect(primary().disabled).toBe(false);
  });

  it('creates and starts the task on the default branch, then closes', async () => {
    await show();
    typeTitle('Fix it');
    fireEvent.change(screen.getByLabelText('description'), {
      target: { value: 'Details' },
    });
    fireEvent.click(primary());

    await waitFor(() => expect(spies.createAndStart).toHaveBeenCalled());
    expect(spies.createAndStart).toHaveBeenCalledWith({
      task: {
        project_id: 'p1',
        title: 'Fix it',
        description: 'Details',
        status: null,
        parent_workspace_id: null,
        image_ids: null,
        shared_task_id: null,
      },
      executor_profile_id: { executor: 'CLAUDE_CODE', variant: null },
      repos: [{ repo_id: 'r1', target_branch: 'main' }],
    });
    expect(spies.createTask).not.toHaveBeenCalled();
    await waitFor(() => expect(isOpen()).toBe(false));
  });

  it('sends the agent and branch the user picked', async () => {
    await show();
    typeTitle('Fix it');
    fireEvent.click(screen.getByText('pick codex'));
    fireEvent.click(screen.getByText('branch:main'));
    expect(screen.getByText('branch:feature')).toBeTruthy();
    fireEvent.click(primary());

    await waitFor(() => expect(spies.createAndStart).toHaveBeenCalled());
    expect(spies.createAndStart.mock.calls[0][0]).toMatchObject({
      executor_profile_id: { executor: 'CODEX', variant: null },
      repos: [{ repo_id: 'r1', target_branch: 'feature' }],
    });
  });

  it('only creates the task when "start" is switched off', async () => {
    await show();
    typeTitle('Later');
    fireEvent.click(autoStartSwitch());
    fireEvent.click(primary());

    await waitFor(() => expect(spies.createTask).toHaveBeenCalled());
    expect(spies.createTask.mock.calls[0][0]).toMatchObject({
      title: 'Later',
      parent_workspace_id: null,
    });
    expect(spies.createAndStart).not.toHaveBeenCalled();
  });

  it('needs an agent to start, but not to only create', async () => {
    state.executorProfile = null;
    await show();
    typeTitle('Fix it');
    expect(primary().disabled).toBe(true);
    fireEvent.click(autoStartSwitch());
    expect(primary().disabled).toBe(false);
  });

  it('needs a branch for the repo before it can start', async () => {
    state.configs = [repoConfig('r1', null)];
    await show();
    typeTitle('Fix it');
    expect(primary().disabled).toBe(true);
    fireEvent.click(screen.getByText('branch:none'));
    expect(primary().disabled).toBe(false);
  });

  it('needs at least one repo to start', async () => {
    state.configs = [];
    await show();
    typeTitle('Fix it');
    expect(primary().disabled).toBe(true);
  });

  // BUG: the validator's "need branch for all repos" only checks the
  // entries in `repoBranches`, which start as just the repos that already
  // have a default branch. In a multi-repo project where one repo has no
  // default branch, the form is valid and starting it sends `repos` without
  // that repo at all. (With a single repo the list is empty, so it's caught.)
  it.skip('needs a branch for every repo before it can start', async () => {
    state.configs = [repoConfig('r1', 'main'), repoConfig('r2', null)];
    await show();
    typeTitle('Fix it');
    expect(screen.getByText('r2:none')).toBeTruthy();
    expect(primary().disabled).toBe(true);
  });

  it('collects a branch per repo when the project has several', async () => {
    state.configs = [repoConfig('r1', 'main'), repoConfig('r2', null)];
    await show();
    typeTitle('Fix it');
    expect(screen.getByText('r2:none')).toBeTruthy();

    fireEvent.click(screen.getByText('r2:none'));
    expect(screen.getByText('r2:r2-picked')).toBeTruthy();
    fireEvent.click(screen.getByText('r1:main'));
    fireEvent.click(primary());

    await waitFor(() => expect(spies.createAndStart).toHaveBeenCalled());
    expect(spies.createAndStart.mock.calls[0][0].repos).toEqual([
      { repo_id: 'r1', target_branch: 'r1-picked' },
      { repo_id: 'r2', target_branch: 'r2-picked' },
    ]);
  });

  it('Shift+Cmd+Enter creates without starting, even with start on', async () => {
    await show();
    typeTitle('Just create');
    fireEvent.click(screen.getByText('shift cmd enter'));

    await waitFor(() => expect(spies.createTask).toHaveBeenCalled());
    expect(spies.createAndStart).not.toHaveBeenCalled();
  });

  // BUG: "create only" (Shift+Cmd+Enter) is meant to skip the agent/branch
  // checks, and useKeySubmitTaskAlt is enabled on the title alone. But the
  // form's canSubmit still holds the onMount/onChange error ("need executor
  // profile"), and TanStack Form's handleSubmit bails out on the first
  // attempt when canSubmit is false (and on later attempts because the
  // stored onChange error makes isValid false). So with no agent configured,
  // or no branch, the shortcut silently does nothing; the user has to flip
  // the "start" switch off instead.
  it.skip('Shift+Cmd+Enter works without an agent configured', async () => {
    state.executorProfile = null;
    await show();
    typeTitle('Just create');
    act(() => state.keyHandlers['submitAlt:dialog']());
    await waitFor(() => expect(spies.createTask).toHaveBeenCalled());
  });

  it('Cmd+Enter submits only when the form is valid', async () => {
    await show();
    act(() => state.keyHandlers['submit:dialog']());
    typeTitle('Go');
    await new Promise((r) => setTimeout(r, 0));
    expect(spies.createAndStart).not.toHaveBeenCalled();

    act(() => state.keyHandlers['submit:dialog']());
    await waitFor(() => expect(spies.createAndStart).toHaveBeenCalledTimes(1));
  });

  it('adds pasted images to the description and sends their ids', async () => {
    spies.upload.mockResolvedValue({
      id: 'img1',
      original_name: 'a.png',
      file_path: '.vibe-images/a.png',
      size_bytes: 1n,
      mime_type: 'image/png',
    });
    await show();
    fireEvent.change(screen.getByLabelText('description'), {
      target: { value: 'See' },
    });
    fireEvent.click(screen.getByText('paste image'));
    await waitFor(() =>
      expect(
        (screen.getByLabelText('description') as HTMLTextAreaElement).value
      ).toBe('See ![a.png](.vibe-images/a.png)')
    );
    expect(spies.uploadForTask).not.toHaveBeenCalled();

    typeTitle('With image');
    fireEvent.click(autoStartSwitch());
    fireEvent.click(primary());
    await waitFor(() => expect(spies.createTask).toHaveBeenCalled());
    expect(spies.createTask.mock.calls[0][0].image_ids).toEqual(['img1']);
  });

  it('ignores a failed image upload', async () => {
    spies.upload.mockRejectedValue(new Error('too big'));
    await show();
    fireEvent.click(screen.getByText('paste image'));
    await waitFor(() => expect(spies.upload).toHaveBeenCalled());
    expect(
      (screen.getByLabelText('description') as HTMLTextAreaElement).value
    ).toBe('');
    // Nothing changed, so closing doesn't ask about discarding.
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(isOpen()).toBe(false));
  });
});

describe('TaskFormDialog: other modes', () => {
  it('creates a subtask under the parent attempt, from its branch', async () => {
    await show({
      mode: 'subtask',
      projectId: 'p1',
      parentTaskAttemptId: 'att-9',
      initialBaseBranch: 'parent-branch',
    });
    expect(spies.useRepoBranchSelection).toHaveBeenCalledWith(
      expect.objectContaining({ initialBranch: 'parent-branch' })
    );
    typeTitle('Child');
    fireEvent.click(primary());
    await waitFor(() => expect(spies.createAndStart).toHaveBeenCalled());
    expect(spies.createAndStart.mock.calls[0][0].task.parent_workspace_id).toBe(
      'att-9'
    );
  });

  it('prefills a duplicate from the original task', async () => {
    const title = await show({
      mode: 'duplicate',
      projectId: 'p1',
      initialTask: editTask,
    });
    expect((title as HTMLInputElement).value).toBe('Old title');
    expect(
      (screen.getByLabelText('description') as HTMLTextAreaElement).value
    ).toBe('Old description');
    fireEvent.click(primary());
    await waitFor(() => expect(spies.createAndStart).toHaveBeenCalled());
    expect(spies.createAndStart.mock.calls[0][0].task).toMatchObject({
      title: 'Old title',
      status: null,
    });
  });

  it('edits title, description and status, keeping existing images', async () => {
    state.taskImages = [{ id: 'old-img' } as ImageResponse];
    const title = await show({
      mode: 'edit',
      projectId: 'p1',
      task: editTask,
    });
    expect((title as HTMLInputElement).value).toBe('Old title');
    // No agent/branch pickers or start switch when editing.
    expect(screen.queryByText('pick codex')).toBeNull();
    expect(screen.queryByRole('switch')).toBeNull();

    typeTitle('New title');
    const status = screen.getByRole('combobox') as HTMLSelectElement;
    expect(status.value).toBe('inprogress');
    fireEvent.change(status, { target: { value: 'done' } });
    fireEvent.click(primary('taskFormDialog.updateTask'));

    await waitFor(() => expect(spies.updateTask).toHaveBeenCalled());
    expect(spies.updateTask).toHaveBeenCalledWith({
      taskId: 't1',
      data: {
        title: 'New title',
        description: 'Old description',
        status: 'done',
        parent_workspace_id: null,
        image_ids: ['old-img'],
      },
    });
    await waitFor(() => expect(isOpen()).toBe(false));
  });

  it('sends null image ids when the task has none', async () => {
    await show({ mode: 'edit', projectId: 'p1', task: editTask });
    typeTitle('New title');
    fireEvent.click(primary('taskFormDialog.updateTask'));
    await waitFor(() => expect(spies.updateTask).toHaveBeenCalled());
    expect(spies.updateTask.mock.calls[0][0].data.image_ids).toBeNull();
  });

  it('uploads images straight onto the task being edited', async () => {
    spies.uploadForTask.mockResolvedValue({
      id: 'img2',
      original_name: 'b.png',
      file_path: 'b.png',
      size_bytes: 1n,
      mime_type: 'image/png',
    });
    await show({ mode: 'edit', projectId: 'p1', task: editTask });
    fireEvent.click(screen.getByText('paste image'));
    await waitFor(() =>
      expect(spies.uploadForTask).toHaveBeenCalledWith('t1', expect.any(File))
    );
    expect(spies.upload).not.toHaveBeenCalled();
  });
});

describe('TaskFormDialog: closing', () => {
  it('closes at once when nothing was entered', async () => {
    await show();
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(isOpen()).toBe(false));
    expect(screen.queryByText('taskFormDialog.discardDialog.title')).toBeNull();
  });

  it('asks before discarding typed text, and can go back to editing', async () => {
    await show();
    typeTitle('Draft');
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(screen.getByText('taskFormDialog.discardDialog.title')).toBeTruthy();

    fireEvent.click(
      screen.getByText('taskFormDialog.discardDialog.continueEditing')
    );
    expect(screen.queryByText('taskFormDialog.discardDialog.title')).toBeNull();
    expect(isOpen()).toBe(true);

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    fireEvent.click(
      screen.getByText('taskFormDialog.discardDialog.discardChanges')
    );
    await waitFor(() => expect(isOpen()).toBe(false));
    expect(spies.createTask).not.toHaveBeenCalled();
    expect(spies.createAndStart).not.toHaveBeenCalled();
  });

  it('Esc in the discard prompt returns to editing', async () => {
    await show();
    typeTitle('Draft');
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    act(() => state.keyHandlers['exit:confirmation']());
    expect(screen.queryByText('taskFormDialog.discardDialog.title')).toBeNull();
    expect(isOpen()).toBe(true);
  });

  it('warns before the page unloads with unsaved changes', async () => {
    await show();
    const clean = new Event('beforeunload', { cancelable: true });
    window.dispatchEvent(clean);
    expect(clean.defaultPrevented).toBe(false);

    typeTitle('Draft');
    const dirty = new Event('beforeunload', { cancelable: true });
    window.dispatchEvent(dirty);
    expect(dirty.defaultPrevented).toBe(true);
  });
});
