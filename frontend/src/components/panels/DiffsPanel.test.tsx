import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Diff, Workspace } from 'shared/types';

// The panel decides which files are open; the stream it reads from and the
// cards it renders are stand-ins that show what it decided.
const stream = vi.hoisted(() => ({ diffs: [] as unknown[] }));
const attemptRepos = vi.hoisted(() => ({ repos: [] as { id: string }[] }));

vi.mock('react-i18next', () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock('@/hooks/useDiffStream', () => ({
  useDiffStream: () => ({ diffs: stream.diffs, error: null }),
}));
vi.mock('@/hooks/useAttemptRepo', () => ({
  useAttemptRepo: () => ({ repos: attemptRepos.repos }),
}));
vi.mock('@/hooks/useDiffSummary', () => ({
  useDiffSummary: () => ({ fileCount: 0, added: 0, deleted: 0, diffs: [] }),
}));
vi.mock('@/components/DiffViewSwitch', () => ({ default: () => null }));
vi.mock('@/components/tasks/Toolbar/GitOperations.tsx', () => ({
  default: () => null,
}));
vi.mock('@/components/DiffCard', () => ({
  default: (props: { diff: Diff; expanded: boolean; onToggle: () => void }) => (
    <button
      data-testid="card"
      aria-expanded={props.expanded}
      onClick={props.onToggle}
    >
      {props.diff.newPath}
    </button>
  ),
}));

import { DiffsPanel } from './DiffsPanel';

const diff = (path: string, overrides: Partial<Diff> = {}): Diff =>
  ({
    change: 'modified',
    oldPath: path,
    newPath: path,
    oldContent: 'a',
    newContent: 'b',
    contentOmitted: false,
    additions: 1,
    deletions: 1,
    repoId: null,
    ...overrides,
  }) as Diff;

const attempt = { id: 'attempt-1' } as Workspace;
const tree = () => <DiffsPanel selectedAttempt={attempt} />;

const open = () =>
  screen
    .getAllByTestId('card')
    .filter((c) => c.getAttribute('aria-expanded') === 'true')
    .map((c) => c.textContent);
const card = (path: string) => screen.getByText(path);
const collapseAll = () =>
  screen.queryByRole('button', { name: 'diff.collapseAll' });
const expandAll = () =>
  screen.queryByRole('button', { name: 'diff.expandAll' });

beforeEach(() => {
  stream.diffs = [];
  attemptRepos.repos = [];
});

afterEach(cleanup);

describe('DiffsPanel', () => {
  it("lists files grouped by repo, in the attempt's repo order", () => {
    attemptRepos.repos = [{ id: 'web' }, { id: 'api' }];
    stream.diffs = [
      diff('api/a.rs', { repoId: 'api' }),
      diff('web/a.ts', { repoId: 'web' }),
      diff('api/b.rs', { repoId: 'api' }),
      diff('web/b.ts', { repoId: 'web' }),
    ];
    render(tree());

    expect(screen.getAllByTestId('card').map((c) => c.textContent)).toEqual([
      'web/a.ts',
      'web/b.ts',
      'api/a.rs',
      'api/b.rs',
    ]);
  });

  it('starts with every file collapsed, small ones included', () => {
    stream.diffs = [
      diff('small.ts', { additions: 1, deletions: 0 }),
      diff('new.ts', { change: 'added', additions: 3, deletions: 0 }),
      diff('huge.ts', { additions: 5000, deletions: 4000 }),
      diff('gone.ts', { change: 'deleted' }),
    ];
    render(tree());

    expect(screen.getAllByTestId('card')).toHaveLength(4);
    expect(open()).toEqual([]);
  });

  it('opens just the file that is tapped, and closes it again', () => {
    stream.diffs = [diff('a.ts'), diff('b.ts')];
    render(tree());

    fireEvent.click(card('b.ts'));
    expect(open()).toEqual(['b.ts']);

    fireEvent.click(card('b.ts'));
    expect(open()).toEqual([]);
  });

  it('collapses files that arrive later, without closing ones already open', () => {
    stream.diffs = [diff('a.ts')];
    const view = render(tree());
    fireEvent.click(card('a.ts'));

    stream.diffs = [diff('a.ts'), diff('b.ts')];
    view.rerender(tree());

    expect(open()).toEqual(['a.ts']);
  });

  it('keeps a file open when the stream sends it again with new content', () => {
    stream.diffs = [diff('a.ts')];
    const view = render(tree());
    fireEvent.click(card('a.ts'));

    stream.diffs = [diff('a.ts', { newContent: 'c', additions: 2 })];
    view.rerender(tree());

    expect(open()).toEqual(['a.ts']);
  });

  it('offers expand-all first, since everything starts collapsed', () => {
    stream.diffs = [diff('a.ts'), diff('b.ts')];
    render(tree());

    expect(collapseAll()).toBeNull();
    fireEvent.click(expandAll()!);

    expect(open()).toEqual(['a.ts', 'b.ts']);
    expect(collapseAll()).not.toBeNull();
  });

  it('collapses everything again from the same button', () => {
    stream.diffs = [diff('a.ts'), diff('b.ts')];
    render(tree());
    fireEvent.click(expandAll()!);
    fireEvent.click(card('a.ts')); // one closed, one open

    fireEvent.click(collapseAll()!);

    expect(open()).toEqual([]);
  });

  it('says there are no changes once it has waited for some', () => {
    vi.useFakeTimers();
    try {
      render(tree());
      expect(screen.queryByText('diff.noChanges')).toBeNull();

      act(() => {
        vi.advanceTimersByTime(3100);
      });

      expect(screen.queryByText('diff.noChanges')).not.toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
});
