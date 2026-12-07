import { describe, expect, it } from 'vitest';
import type { Diff, RepoBranchStatus } from 'shared/types';

import {
  groupReposByEdits,
  hasEdits,
  pickDefaultRepoId,
  summarizeRepoChanges,
  type RepoChangeSummary,
} from './repoChangeSummary';

function diff(repoId: string | null, additions: number, deletions = 0): Diff {
  return {
    change: 'modified',
    oldPath: 'f',
    newPath: 'f',
    oldContent: null,
    newContent: null,
    contentOmitted: true,
    additions,
    deletions,
    repoId,
  };
}

function status(
  repo_id: string,
  commits_ahead: number | null,
  commits_behind: number | null
): RepoBranchStatus {
  return { repo_id, commits_ahead, commits_behind } as RepoBranchStatus;
}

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

const repos = [{ id: 'a' }, { id: 'b' }, { id: 'c' }];
const ids = (rs: { id: string }[]) => rs.map((r) => r.id);

describe('summarizeRepoChanges', () => {
  it('totals files and lines per repo and attaches ahead/behind', () => {
    const result = summarizeRepoChanges(
      ['a', 'b'],
      [diff('a', 3, 1), diff('a', null as unknown as number, 2), diff('b', 5)],
      [status('a', 2, 1)]
    );
    expect(result.a).toEqual({
      fileCount: 2,
      added: 3,
      deleted: 3,
      commitsAhead: 2,
      commitsBehind: 1,
    });
    expect(result.b).toEqual(summary({ fileCount: 1, added: 5 }));
  });

  it('includes repos with no diffs and ignores diffs for unknown repos', () => {
    const result = summarizeRepoChanges(
      ['a'],
      [diff('zzz', 9), diff(null, 9)],
      null
    );
    expect(Object.keys(result)).toEqual(['a']);
    expect(result.a).toEqual(summary({}));
  });
});

describe('hasEdits', () => {
  it('counts changed files or commits ahead as edits', () => {
    expect(hasEdits(undefined)).toBe(false);
    expect(hasEdits(summary({ commitsBehind: 4 }))).toBe(false);
    expect(hasEdits(summary({ fileCount: 1 }))).toBe(true);
    expect(hasEdits(summary({ commitsAhead: 1 }))).toBe(true);
  });
});

describe('groupReposByEdits', () => {
  it('puts edited repos first, most edits first; unedited keep order', () => {
    const { edited, unedited } = groupReposByEdits([...repos, { id: 'd' }], {
      a: summary({}),
      b: summary({ fileCount: 1, added: 2 }),
      c: summary({}),
      d: summary({ fileCount: 1, added: 10, deleted: 1 }),
    });
    expect(ids(edited)).toEqual(['d', 'b']);
    expect(ids(unedited)).toEqual(['a', 'c']);
  });

  it('breaks line-count ties by file count then commits ahead', () => {
    const { edited } = groupReposByEdits(repos, {
      a: summary({ fileCount: 1, added: 4 }),
      b: summary({ fileCount: 2, added: 4 }),
      c: summary({ fileCount: 1, added: 4, commitsAhead: 3 }),
    });
    expect(ids(edited)).toEqual(['b', 'c', 'a']);
  });
});

describe('pickDefaultRepoId', () => {
  const summaries = {
    a: summary({}),
    b: summary({ fileCount: 1, added: 2 }),
    c: summary({ fileCount: 3, added: 30 }),
  };

  it('moves an unedited selection to the most edited repo', () => {
    expect(pickDefaultRepoId(repos, summaries, 'a')).toBe('c');
    expect(pickDefaultRepoId(repos, summaries, null)).toBe('c');
  });

  it('keeps a selection that already has edits', () => {
    expect(pickDefaultRepoId(repos, summaries, 'b')).toBe('b');
  });

  it('keeps the current repo (or the first) when nothing is edited', () => {
    expect(pickDefaultRepoId(repos, {}, 'b')).toBe('b');
    expect(pickDefaultRepoId(repos, {}, null)).toBe('a');
    expect(pickDefaultRepoId(repos, {}, 'gone')).toBe('a');
    expect(pickDefaultRepoId([], {}, null)).toBeNull();
  });
});
