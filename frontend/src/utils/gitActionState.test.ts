import { describe, expect, it } from 'vitest';

import type { Merge, RepoBranchStatus } from 'shared/types';
import { getMergeState, getRebaseState } from './gitActionState';

const status = (overrides: Partial<RepoBranchStatus> = {}) =>
  ({
    repo_id: 'repo-1',
    repo_name: 'demo',
    target_branch_name: 'main',
    commits_ahead: 2,
    commits_behind: 0,
    uncommitted_count: 0,
    untracked_count: 0,
    conflicted_files: [],
    is_rebase_in_progress: false,
    is_target_remote: false,
    merges: [],
    ...overrides,
  }) as unknown as RepoBranchStatus;

const pr = (prStatus: 'open' | 'merged') =>
  ({ type: 'pr', pr_info: { status: prStatus } }) as unknown as Merge;

// `object`, so the `as const` tables below (readonly arrays) can be passed.
type Overrides = object;
const merge = (o: Overrides = {}, isAttemptRunning = false) =>
  getMergeState({
    status: status(o as Partial<RepoBranchStatus>),
    isAttemptRunning,
  });
const rebase = (o: Overrides = {}, isAttemptRunning = false) =>
  getRebaseState({
    status: status(o as Partial<RepoBranchStatus>),
    isAttemptRunning,
  });

describe('getMergeState', () => {
  it('is enabled with commits ahead, nothing behind, and a clean tree', () => {
    expect(merge()).toEqual({ enabled: true, blocker: null, count: 2 });
  });

  it.each([
    ['nothing to merge', { commits_ahead: 0 }, 'nothingToMerge'],
    ['the target moved on', { commits_behind: 1 }, 'behind'],
    ['uncommitted edits', { uncommitted_count: 3 }, 'uncommitted'],
    ['a remote target', { is_target_remote: true }, 'remoteTarget'],
    ['an open PR', { merges: [pr('open')] }, 'openPr'],
    ['a merged PR', { merges: [pr('merged')] }, 'mergedPr'],
    ['conflicts', { conflicted_files: ['a.ts'] }, 'conflicts'],
    [
      'a rebase in progress',
      { is_rebase_in_progress: true },
      'rebaseInProgress',
    ],
  ] as const)('is blocked by %s', (_, overrides, blocker) => {
    expect(merge(overrides)).toMatchObject({ enabled: false, blocker });
  });

  it('is blocked while the agent runs', () => {
    expect(merge({}, true)).toMatchObject({ blocker: 'agentRunning' });
  });

  it('ignores untracked files, which the server ignores too', () => {
    expect(merge({ untracked_count: 4 }).enabled).toBe(true);
  });

  it('treats unknown counts as nothing to merge', () => {
    expect(
      merge({
        commits_ahead: null,
        commits_behind: null,
        uncommitted_count: null,
      })
    ).toMatchObject({ blocker: 'nothingToMerge', count: 0 });
  });

  it('names the reason that has to be dealt with first', () => {
    // Rebasing is pointless while there is nothing to merge.
    expect(merge({ commits_ahead: 0, commits_behind: 2 }).blocker).toBe(
      'nothingToMerge'
    );
    // Rebase before committing: the rebase would refuse the dirty tree.
    expect(merge({ commits_behind: 2, uncommitted_count: 1 }).blocker).toBe(
      'behind'
    );
    expect(
      merge({ conflicted_files: ['a.ts'], commits_ahead: 0 }, true).blocker
    ).toBe('agentRunning');
  });
});

describe('getRebaseState', () => {
  it('is enabled when the target has new commits', () => {
    expect(rebase({ commits_behind: 3 })).toEqual({
      enabled: true,
      blocker: null,
      count: 3,
    });
  });

  it('has nothing to do when up to date', () => {
    expect(rebase()).toMatchObject({ enabled: false, blocker: 'upToDate' });
  });

  it('is blocked by uncommitted changes, not by untracked files', () => {
    expect(rebase({ commits_behind: 1, uncommitted_count: 2 }).blocker).toBe(
      'uncommitted'
    );
    expect(rebase({ commits_behind: 1, untracked_count: 2 }).enabled).toBe(
      true
    );
  });

  it('is not blocked by an open PR or a remote target', () => {
    expect(
      rebase({
        commits_behind: 1,
        merges: [pr('open')],
        is_target_remote: true,
      }).enabled
    ).toBe(true);
  });

  it.each([
    ['the agent running', {}, true, 'agentRunning'],
    ['conflicts', { conflicted_files: ['a.ts'] }, false, 'conflicts'],
    [
      'a rebase in progress',
      { is_rebase_in_progress: true },
      false,
      'rebaseInProgress',
    ],
  ] as const)('is blocked by %s', (_, overrides, running, blocker) => {
    expect(rebase({ commits_behind: 1, ...overrides }, running).blocker).toBe(
      blocker
    );
  });
});
