import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import NiceModal from '@ebay/nice-modal-react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type {
  ExecutionProcess,
  ExecutionProcessRepoState,
  RepoBranchStatus,
} from 'shared/types';

const state = vi.hoisted(() => ({
  submit: null as null | { handler: () => void; when: boolean },
}));
const getRepoStates = vi.hoisted(() => vi.fn());

vi.mock('react-i18next', async (importOriginal) => ({
  ...(await importOriginal<typeof import('react-i18next')>()),
  useTranslation: () => ({
    t: (key: string, opts?: { count?: number }) =>
      opts?.count !== undefined ? `${key}:${opts.count}` : key,
  }),
}));
vi.mock('@/keyboard/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/keyboard/hooks')>()),
  useKeySubmitTask: (handler: () => void, opts: { when: boolean }) => {
    state.submit = { handler, when: opts.when };
  },
}));
vi.mock('@/lib/api', () => ({ executionProcessesApi: { getRepoStates } }));

import {
  RestoreLogsDialog,
  type RestoreLogsDialogProps,
  type RestoreLogsDialogResult,
} from './RestoreLogsDialog';

const processes = [
  { id: 'p1', run_reason: 'codingagent', dropped: false },
  { id: 'p2', run_reason: 'codingagent', dropped: false },
  { id: 'p3', run_reason: 'setupscript', dropped: false },
  { id: 'p4', run_reason: 'cleanupscript', dropped: false },
] as ExecutionProcess[];

const branch = (overrides: Partial<RepoBranchStatus> = {}): RepoBranchStatus =>
  ({
    repo_id: 'r1',
    repo_name: 'app',
    head_oid: 'head000',
    has_uncommitted_changes: false,
    uncommitted_count: 0,
    untracked_count: 0,
    ...overrides,
  }) as RepoBranchStatus;

const show = async (props: Partial<RestoreLogsDialogProps> = {}) => {
  render(
    <NiceModal.Provider>
      <div />
    </NiceModal.Provider>
  );
  let result!: Promise<RestoreLogsDialogResult>;
  await act(async () => {
    result = RestoreLogsDialog.show({
      executionProcessId: 'p2',
      branchStatus: [branch()],
      processes,
      ...props,
    });
  });
  // Wrapped: returning the promise itself would wait for the dialog to close.
  return { result };
};

const confirmButton = (name = 'restoreLogsDialog.buttons.retry') =>
  screen.getByRole('button', { name }) as HTMLButtonElement;
const switchFor = (label: string) =>
  screen.getByText(label).closest('[role="switch"]') as HTMLElement;
const RESET_ON = 'restoreLogsDialog.resetWorktree.enabled';
const RESET_OFF = 'restoreLogsDialog.resetWorktree.disabled';

/** The process started at `sha`; the repo is now at `head000`. */
const repoStartedAt = (sha: string | null, repo_id = 'r1') =>
  ({ repo_id, before_head_commit: sha }) as ExecutionProcessRepoState;

beforeEach(() => {
  state.submit = null;
  getRepoStates.mockReset();
  getRepoStates.mockResolvedValue([repoStartedAt('head000')]);
});

afterEach(async () => {
  await act(async () => RestoreLogsDialog.remove());
  cleanup();
});

describe('RestoreLogsDialog', () => {
  it('warns which later processes a retry deletes, then confirms', async () => {
    const { result } = await show();
    await screen.findByText('restoreLogsDialog.historyChange.title');
    expect(getRepoStates).toHaveBeenCalledWith('p2');
    expect(
      screen.getByText(/restoreLogsDialog\.historyChange\.andLaterProcesses:2/)
    ).toBeTruthy();
    // p3 + p4: one setup and one cleanup script.
    expect(
      screen.getByText(/restoreLogsDialog\.historyChange\.scriptProcesses:2/)
        .textContent
    ).toContain('setupCleanupBreakdown');
    // Repo is still at the commit the process started from: no reset offered.
    expect(screen.queryByText(RESET_OFF)).toBeNull();

    fireEvent.click(confirmButton());
    expect(await result).toEqual({
      action: 'confirmed',
      performGitReset: false,
      forceWhenDirty: false,
    });
  });

  it('in reset mode, counts the target process too', async () => {
    await show({ mode: 'reset' });
    expect(
      await screen.findByText(
        /restoreLogsDialog\.historyChange\.willDeleteProcesses:3/
      )
    ).toBeTruthy();
    expect(screen.getByText(/codingAgentRuns:1/)).toBeTruthy();
    expect(screen.getByText(/restoreLogsDialog\.titleReset/)).toBeTruthy();
    expect(confirmButton('restoreLogsDialog.buttons.reset')).toBeTruthy();
  });

  it('shows no history warning when nothing follows the target', async () => {
    await show({ executionProcessId: 'p4' });
    await screen.findByRole('button', {
      name: 'restoreLogsDialog.buttons.retry',
    });
    expect(screen.queryByText('restoreLogsDialog.historyChange.title')).toBe(
      null
    );
  });

  it('is disabled while the repo states load', async () => {
    getRepoStates.mockReturnValue(new Promise(() => {}));
    await show();
    expect(confirmButton().disabled).toBe(true);
    expect(state.submit?.when).toBe(false);
  });

  it('stays usable, without a reset, when the repo states fail to load', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    getRepoStates.mockRejectedValue(new Error('boom'));
    const { result } = await show({ initialWorktreeResetOn: true });
    expect(
      await screen.findByText('restoreLogsDialog.repoStateUnavailable')
    ).toBeTruthy();
    expect(screen.queryByText(RESET_ON)).toBeNull();
    expect(confirmButton().disabled).toBe(false);

    fireEvent.click(confirmButton());
    // Never reset a worktree whose state the user wasn't shown.
    expect(await result).toEqual({
      action: 'confirmed',
      performGitReset: false,
      forceWhenDirty: false,
    });
  });

  it('offers a worktree reset when a clean repo has moved on', async () => {
    getRepoStates.mockResolvedValue([repoStartedAt('abcdef123456')]);
    const { result } = await show();
    await screen.findByText(RESET_OFF);
    fireEvent.click(switchFor(RESET_OFF));
    expect(screen.getByText(RESET_ON)).toBeTruthy();
    expect(screen.getByText('abcdef1')).toBeTruthy();

    fireEvent.click(confirmButton());
    expect(await result).toMatchObject({
      action: 'confirmed',
      performGitReset: true,
    });
  });

  it('labels each repo when several need resetting', async () => {
    getRepoStates.mockResolvedValue([
      repoStartedAt('aaaaaaa1', 'r1'),
      repoStartedAt('bbbbbbb2', 'r2'),
    ]);
    await show({
      branchStatus: [branch(), branch({ repo_id: 'r2', repo_name: 'lib' })],
      initialWorktreeResetOn: true,
    });
    expect(await screen.findByText(/\(2 repos\)/)).toBeTruthy();
    expect(screen.getByText('app:')).toBeTruthy();
    expect(screen.getByText('lib:')).toBeTruthy();
  });

  describe('with uncommitted changes', () => {
    const dirty = [
      branch({
        has_uncommitted_changes: true,
        uncommitted_count: 3,
        untracked_count: 2,
      }),
    ];

    it('must be acknowledged before confirming', async () => {
      const { result } = await show({ branchStatus: dirty });
      await screen.findByText(
        'restoreLogsDialog.uncommittedChanges.acknowledgeLabel'
      );
      const ack = switchFor(
        'restoreLogsDialog.uncommittedChanges.acknowledgeLabel'
      );
      expect(
        screen.getByText(/uncommittedChanges\.description:3/).textContent
      ).toContain('andUntracked:2');
      expect(confirmButton().disabled).toBe(true);
      expect(state.submit?.when).toBe(false);

      fireEvent.click(ack);
      expect(ack.getAttribute('aria-checked')).toBe('true');
      expect(confirmButton().disabled).toBe(false);
      expect(state.submit?.when).toBe(true);

      // Cmd+Enter confirms too.
      act(() => state.submit!.handler());
      expect(await result).toEqual({
        action: 'confirmed',
        performGitReset: false,
        forceWhenDirty: false,
      });
    });

    it('will not reset without force, and the reset can only be switched off', async () => {
      await show({ branchStatus: dirty, initialWorktreeResetOn: true });
      await screen.findByText(
        'restoreLogsDialog.resetWorktree.disabledUncommitted'
      );
      const resetSwitch = switchFor(
        'restoreLogsDialog.resetWorktree.disabledUncommitted'
      );
      fireEvent.click(
        switchFor('restoreLogsDialog.uncommittedChanges.acknowledgeLabel')
      );
      // Reset is on and would discard changes: blocked until forced or off.
      expect(confirmButton().disabled).toBe(true);

      fireEvent.click(resetSwitch);
      expect(confirmButton().disabled).toBe(false);
      // Clicking again doesn't turn it back on without force.
      fireEvent.click(resetSwitch);
      expect(confirmButton().disabled).toBe(false);
    });

    it('can force a reset that discards them', async () => {
      const { result } = await show({ branchStatus: dirty });
      await screen.findByText('restoreLogsDialog.resetWorktree.forceReset');
      fireEvent.click(switchFor('restoreLogsDialog.resetWorktree.forceReset'));
      expect(
        screen.getByText(
          'restoreLogsDialog.resetWorktree.uncommittedWillDiscard'
        )
      ).toBeTruthy();
      expect(screen.getByText(RESET_ON)).toBeTruthy();
      fireEvent.click(
        switchFor('restoreLogsDialog.uncommittedChanges.acknowledgeLabel')
      );

      fireEvent.click(confirmButton());
      expect(await result).toEqual({
        action: 'confirmed',
        performGitReset: true,
        forceWhenDirty: true,
      });
    });
  });

  it('Cancel resolves canceled', async () => {
    const { result } = await show();
    fireEvent.click(
      await screen.findByRole('button', { name: 'common:buttons.cancel' })
    );
    expect(await result).toEqual({ action: 'canceled' });
  });

  it('Escape cancels', async () => {
    const { result } = await show();
    const title = await screen.findByText(/restoreLogsDialog\.title/);
    fireEvent.keyDown(title, { key: 'Escape' });
    expect(await result).toEqual({ action: 'canceled' });
  });
});
