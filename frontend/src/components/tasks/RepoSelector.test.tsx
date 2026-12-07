import { cleanup, render } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Repo } from 'shared/types';
import type { RepoChangeSummary } from '@/utils/repoChangeSummary';

// Echo the key and interpolation values so assertions don't depend on copy.
vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string, opts?: string | Record<string, unknown>) =>
      typeof opts === 'object'
        ? `${key}:${Object.entries(opts)
            .filter(([k]) => k !== 'defaultValue')
            .map(([k, v]) => `${k}=${v}`)
            .join(',')}`
        : key,
  }),
}));

// Radix only renders menu content once opened via pointer events, which jsdom
// doesn't drive well; render everything inline instead.
vi.mock('@/components/ui/dropdown-menu.tsx', () => ({
  DropdownMenu: ({ children }: { children: React.ReactNode }) => (
    <div>{children}</div>
  ),
  DropdownMenuTrigger: ({ children }: { children: React.ReactNode }) => (
    <div>{children}</div>
  ),
  DropdownMenuContent: ({ children }: { children: React.ReactNode }) => (
    <div data-testid="content">{children}</div>
  ),
  DropdownMenuItem: ({ children }: { children: React.ReactNode }) => (
    <div data-testid="item">{children}</div>
  ),
  DropdownMenuSeparator: () => <hr />,
}));

import RepoSelector from './RepoSelector';

afterEach(cleanup);

const repo = (id: string) =>
  ({ id, display_name: `repo-${id}` }) as unknown as Repo;
const repos = [repo('a'), repo('b'), repo('c')];

function summary(overrides: Partial<RepoChangeSummary>): RepoChangeSummary {
  return {
    fileCount: 0,
    added: 0,
    deleted: 0,
    commitsAhead: null,
    commitsBehind: null,
    ...overrides,
  };
}

function renderSelector(summaries?: Record<string, RepoChangeSummary>) {
  const { getByTestId } = render(
    <RepoSelector
      repos={repos}
      selectedRepoId="a"
      onRepoSelect={() => {}}
      summaries={summaries}
    />
  );
  const content = getByTestId('content');
  // Each child is either an item or the separator
  const rows = Array.from(content.children).map((el) =>
    el.tagName === 'HR' ? '---' : (el.textContent ?? '')
  );
  return rows;
}

describe('RepoSelector', () => {
  it('lists repos in order without stats when no summaries are given', () => {
    expect(renderSelector()).toEqual(['repo-a', 'repo-b', 'repo-c']);
  });

  it('puts edited repos (most edits first) above a divider', () => {
    const rows = renderSelector({
      a: summary({}),
      b: summary({ fileCount: 1, added: 2, deleted: 1 }),
      c: summary({ fileCount: 4, added: 40, deleted: 3 }),
    });
    expect(rows.map((r) => r.split('diff.')[0])).toEqual([
      'repo-c',
      'repo-b',
      '---',
      'repo-arepos.selector.noChanges',
    ]);
    expect(rows[0]).toContain('diff.filesChanged:count=4 +40 -3');
  });

  it('shows commits ahead/behind when known', () => {
    const rows = renderSelector({
      a: summary({ commitsAhead: 2, commitsBehind: 5, fileCount: 1 }),
      b: summary({}),
      c: summary({}),
    });
    expect(rows[0]).toContain('repos.selector.aheadBehind:ahead=2,behind=5');
    expect(rows[2]).not.toContain('aheadBehind');
  });

  it('omits the divider when every repo is unedited', () => {
    expect(renderSelector({})).not.toContain('---');
  });
});
