import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Diff } from 'shared/types';

// Building a diff is the expensive part of this card (it parses and
// highlights both versions of the file), so the builder is a spy: what's
// under test is when the card asks for one.
const generateDiffFile = vi.hoisted(() => vi.fn());
vi.mock('@git-diff-view/file', () => ({ generateDiffFile }));
vi.mock('@git-diff-view/react', () => ({
  DiffModeEnum: { Split: 'split', Unified: 'unified' },
  SplitSide: { old: 1, new: 2 },
  DiffView: () => <div data-testid="diff-view" />,
}));
vi.mock('@/styles/diff-style-overrides.css', () => ({}));
vi.mock('@/components/ConfigProvider', () => ({
  useUserSystem: () => ({ config: { theme: 'LIGHT' } }),
}));
vi.mock('@/contexts/ReviewProvider', () => ({
  useReview: () => ({ comments: [], drafts: {}, setDraft: vi.fn() }),
}));
vi.mock('@/contexts/ProjectContext', () => ({
  useProject: () => ({ projectId: 'project-1' }),
}));
vi.mock('@/components/diff/CommentWidgetLine', () => ({
  CommentWidgetLine: () => null,
}));
vi.mock('@/components/diff/ReviewCommentRenderer', () => ({
  ReviewCommentRenderer: () => null,
}));
const openEditor = vi.hoisted(() => vi.fn());
vi.mock('@/lib/api', () => ({ attemptsApi: { openEditor } }));

import DiffCard from './DiffCard';

const makeDiff = (overrides: Partial<Diff> = {}): Diff =>
  ({
    change: 'modified',
    oldPath: 'src/app.ts',
    newPath: 'src/app.ts',
    oldContent: 'const a = 1;\n',
    newContent: 'const a = 2;\n',
    contentOmitted: false,
    additions: 12,
    deletions: 7,
    repoId: null,
    ...overrides,
  }) as Diff;

const setup = (
  props: { diff?: Diff; expanded?: boolean; onToggle?: () => void } = {}
) => {
  const onToggle = props.onToggle ?? vi.fn();
  const tree = (expanded: boolean) => (
    <DiffCard
      diff={props.diff ?? makeDiff()}
      expanded={expanded}
      onToggle={onToggle}
      selectedAttempt={null}
    />
  );
  const view = render(tree(props.expanded ?? false));
  return { onToggle, setExpanded: (e: boolean) => view.rerender(tree(e)) };
};

beforeEach(() => {
  generateDiffFile.mockReset();
  generateDiffFile.mockImplementation(() => ({
    initRaw: vi.fn(),
    additionLength: 99,
    deletionLength: 88,
  }));
  openEditor.mockReset();
  openEditor.mockResolvedValue({});
});

afterEach(cleanup);

describe('DiffCard, collapsed', () => {
  it('does not build the diff', () => {
    setup();
    expect(generateDiffFile).not.toHaveBeenCalled();
    expect(screen.queryByTestId('diff-view')).toBeNull();
  });

  it('still names the file and shows the line counts from the server', () => {
    setup();
    expect(screen.getByText('src/app.ts')).toBeTruthy();
    expect(screen.getByText('+12')).toBeTruthy();
    expect(screen.getByText('-7')).toBeTruthy();
  });

  it('shows zero counts when the server sent none', () => {
    setup({ diff: makeDiff({ additions: null, deletions: null }) });
    expect(screen.getByText('+0')).toBeTruthy();
    expect(screen.getByText('-0')).toBeTruthy();
  });

  it('stays unbuilt across re-renders', () => {
    const { setExpanded } = setup();
    setExpanded(false);
    setExpanded(false);
    expect(generateDiffFile).not.toHaveBeenCalled();
  });
});

describe('DiffCard, expanded', () => {
  it('builds the diff once and shows it', () => {
    const { setExpanded } = setup({ expanded: true });
    expect(screen.queryByTestId('diff-view')).not.toBeNull();

    setExpanded(true);
    expect(generateDiffFile).toHaveBeenCalledTimes(1);
  });

  it('builds the diff when a collapsed card is opened', () => {
    const { setExpanded } = setup();
    setExpanded(true);
    expect(generateDiffFile).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('diff-view')).not.toBeNull();
  });

  it('keeps showing the server counts, so they do not jump on opening', () => {
    setup({ expanded: true });
    expect(screen.getByText('+12')).toBeTruthy();
    expect(screen.getByText('-7')).toBeTruthy();
  });

  it('falls back to counting from the diff when the server sent no counts', () => {
    setup({
      expanded: true,
      diff: makeDiff({ additions: null, deletions: null }),
    });
    expect(screen.getByText('+99')).toBeTruthy();
    expect(screen.getByText('-88')).toBeTruthy();
  });

  it('builds nothing for a file whose content was left out for size', () => {
    setup({ expanded: true, diff: makeDiff({ contentOmitted: true }) });
    expect(generateDiffFile).not.toHaveBeenCalled();
    expect(screen.getByText(/Content omitted due to file size/)).toBeTruthy();
  });

  it('survives the diff failing to build', () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {});
    generateDiffFile.mockImplementation(() => {
      throw new Error('bad input');
    });
    setup({ expanded: true });
    expect(screen.queryByTestId('diff-view')).toBeNull();
    expect(logged).toHaveBeenCalled();
  });
});

describe('DiffCard header', () => {
  it('toggles from anywhere on the header, not just the chevron', () => {
    const { onToggle } = setup();
    fireEvent.click(screen.getByText('src/app.ts'));
    expect(onToggle).toHaveBeenCalledTimes(1);
  });

  it('toggles once, not twice, from the chevron', () => {
    const { onToggle } = setup();
    fireEvent.click(screen.getByTitle('Expand'));
    expect(onToggle).toHaveBeenCalledTimes(1);
  });

  it('marks the chevron with the state of the card', () => {
    const { setExpanded } = setup();
    expect(screen.getByTitle('Expand').getAttribute('aria-expanded')).toBe(
      'false'
    );
    setExpanded(true);
    expect(screen.getByTitle('Collapse').getAttribute('aria-expanded')).toBe(
      'true'
    );
  });

  it('opens the file in the IDE without toggling the card', () => {
    const onToggle = vi.fn();
    render(
      <DiffCard
        diff={makeDiff()}
        expanded={false}
        onToggle={onToggle}
        selectedAttempt={{ id: 'attempt-1' } as never}
      />
    );
    fireEvent.click(screen.getByTitle('Open in IDE'));
    expect(openEditor).toHaveBeenCalledWith('attempt-1', {
      editor_type: null,
      file_path: 'src/app.ts',
    });
    expect(onToggle).not.toHaveBeenCalled();
  });
});
