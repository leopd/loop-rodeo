import { act, cleanup, fireEvent, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ComponentProps } from 'react';
import type { RepoBranchStatus } from 'shared/types';

import { renderWithProviders } from '@/test/render';
import { FollowUpConflictSection } from './FollowUpConflictSection';

// The real ConflictBanner and the real abort hook run here; only the API call
// and the editor launcher are stood in for.

const h = vi.hoisted(() => ({
  abort: vi.fn(),
  openInEditor: vi.fn(),
  editorEnabled: true,
}));

vi.mock('@/lib/api', () => ({
  attemptsApi: { abortConflicts: h.abort },
}));
vi.mock('@/hooks/useOpenInEditor', () => ({
  useOpenInEditor: () => h.openInEditor,
}));
vi.mock('@/hooks/useEditorEnabled', () => ({
  useEditorEnabled: () => h.editorEnabled,
}));

beforeEach(() => {
  h.editorEnabled = true;
  h.abort.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const repo = (overrides: Partial<RepoBranchStatus> = {}) =>
  ({
    repo_id: 'repo-1',
    repo_name: 'app',
    target_branch_name: 'main',
    is_rebase_in_progress: false,
    conflicted_files: [],
    conflict_op: null,
    ...overrides,
  }) as unknown as RepoBranchStatus;

type Props = ComponentProps<typeof FollowUpConflictSection>;
const renderSection = (props: Partial<Props> = {}) =>
  renderWithProviders(
    <FollowUpConflictSection
      workspaceId="ws-1"
      attemptBranch="vk/fix"
      branchStatus={[
        repo({ repo_id: 'clean' }),
        repo({
          conflicted_files: ['src/a.ts', 'src/b.ts'],
          conflict_op: 'rebase',
        }),
      ]}
      isEditable
      onResolve={vi.fn()}
      enableResolve
      enableAbort
      conflictResolutionInstructions="Resolve these please"
      {...props}
    />
  );

const btn = (name: string | RegExp) =>
  screen.getByRole('button', { name }) as HTMLButtonElement;

describe('FollowUpConflictSection', () => {
  it('renders nothing when no repo has conflicts', () => {
    const { container } = renderSection({ branchStatus: [repo()] });
    expect(container.innerHTML).toBe('');
  });

  it('describes the conflicted repo and lists its files', () => {
    renderSection();
    const banner = screen.getByRole('status');
    expect(banner.textContent).toContain("'vk/fix' → 'main'");
    expect(banner.textContent).toContain('src/a.ts');
    expect(banner.textContent).toContain('src/b.ts');
  });

  it('shows the banner for a rebase in progress with no conflicted files yet', () => {
    renderSection({
      branchStatus: [repo({ is_rebase_in_progress: true })],
    });
    expect(screen.getByRole('status')).toBeTruthy();
  });

  it('previews the resolution instructions only when resolving is possible', () => {
    renderSection();
    expect(screen.getByText('Resolve these please')).toBeTruthy();
    cleanup();
    renderSection({ enableResolve: false });
    expect(screen.queryByText('Resolve these please')).toBeNull();
    expect(btn('Resolve conflicts').disabled).toBe(true);
  });

  it('resolves through the follow-up send', () => {
    const onResolve = vi.fn();
    renderSection({ onResolve });
    fireEvent.click(btn('Resolve conflicts'));
    expect(onResolve).toHaveBeenCalledTimes(1);
  });

  it('opens the first conflicted file in the editor', () => {
    renderSection();
    fireEvent.click(btn('Open in Editor'));
    expect(h.openInEditor).toHaveBeenCalledWith({ filePath: 'src/a.ts' });
  });

  it('opens the worktree when no file is listed', () => {
    renderSection({
      branchStatus: [repo({ is_rebase_in_progress: true })],
    });
    fireEvent.click(btn('Open in Editor'));
    expect(h.openInEditor).toHaveBeenCalledWith(undefined);
  });

  it('hides Open in Editor when editors are turned off', () => {
    h.editorEnabled = false;
    renderSection();
    expect(screen.queryByRole('button', { name: 'Open in Editor' })).toBeNull();
  });

  it('aborts the conflicted repo, disabling the buttons meanwhile', async () => {
    let finish!: () => void;
    h.abort.mockReturnValue(new Promise<void>((r) => (finish = r)));
    renderSection();
    await act(async () => {
      fireEvent.click(btn(/^Abort/));
    });
    expect(h.abort).toHaveBeenCalledWith('ws-1', { repo_id: 'repo-1' });
    expect(btn(/^Abort/).disabled).toBe(true);
    expect(btn('Resolve conflicts').disabled).toBe(true);

    // A second click while aborting does nothing.
    fireEvent.click(btn(/^Abort/));
    expect(h.abort).toHaveBeenCalledTimes(1);

    await act(async () => finish());
    expect(btn(/^Abort/).disabled).toBe(false);
  });

  it('logs a failed abort and re-enables the buttons', async () => {
    const err = vi.spyOn(console, 'error').mockImplementation(() => {});
    h.abort.mockRejectedValue(new Error('git says no'));
    renderSection();
    await act(async () => {
      fireEvent.click(btn(/^Abort/));
    });
    expect(err).toHaveBeenCalledWith(
      'Failed to abort conflicts',
      expect.any(Error)
    );
    expect(btn(/^Abort/).disabled).toBe(false);
    err.mockRestore();
  });

  it('disables abort when the caller does not allow it', () => {
    renderSection({ enableAbort: false });
    expect(btn(/^Abort/).disabled).toBe(true);
  });

  it('does nothing without a workspace', async () => {
    renderSection({ workspaceId: undefined });
    await act(async () => {
      fireEvent.click(btn(/^Abort/));
    });
    fireEvent.click(btn('Open in Editor'));
    expect(h.abort).not.toHaveBeenCalled();
    expect(h.openInEditor).not.toHaveBeenCalled();
  });
});
