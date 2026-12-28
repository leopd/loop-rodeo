import { describe, expect, it } from 'vitest';
import type {
  ExecutionProcess,
  ExecutionProcessRepoState,
  RepoBranchStatus,
} from 'shared/types';
import { deletedProcesses, summarizeRepoReset } from './restoreLogsUtils';

const proc = (
  id: string,
  run_reason: ExecutionProcess['run_reason'],
  dropped = false
) => ({ id, run_reason, dropped }) as ExecutionProcess;

const history = [
  proc('setup', 'setupscript'),
  proc('agent1', 'codingagent'),
  proc('dev', 'devserver'),
  proc('agent2', 'codingagent'),
  proc('gone', 'codingagent', true),
  proc('cleanup', 'cleanupscript'),
  proc('setup2', 'setupscript'),
];

describe('deletedProcesses', () => {
  it('on retry, drops only what came after the target', () => {
    // agent2, cleanup, setup2: the dev server and the dropped run don't count.
    expect(deletedProcesses(history, 'agent1', 'retry')).toEqual({
      deletedCount: 3,
      deletedCoding: 1,
      deletedSetup: 1,
      deletedCleanup: 1,
    });
  });

  it('on reset, drops the target too', () => {
    expect(deletedProcesses(history, 'agent1', 'reset')).toMatchObject({
      deletedCount: 4,
      deletedCoding: 2,
    });
  });

  it('cannot target a hidden process', () => {
    expect(deletedProcesses(history, 'dev', 'reset').deletedCount).toBe(0);
    expect(deletedProcesses(history, 'gone', 'reset').deletedCount).toBe(0);
  });

  it('drops nothing when the target is the last process, or unknown', () => {
    expect(deletedProcesses(history, 'setup2', 'retry').deletedCount).toBe(0);
    expect(deletedProcesses(history, 'missing', 'reset').deletedCount).toBe(0);
    expect(deletedProcesses(undefined, 'agent1', 'reset').deletedCount).toBe(0);
  });
});

const repoState = (
  repo_id: string,
  before_head_commit: string | null
): ExecutionProcessRepoState =>
  ({ repo_id, before_head_commit }) as ExecutionProcessRepoState;

const status = (
  repo_id: string,
  overrides: Partial<RepoBranchStatus> = {}
): RepoBranchStatus =>
  ({
    repo_id,
    repo_name: `name-${repo_id}`,
    head_oid: 'aaa',
    has_uncommitted_changes: false,
    uncommitted_count: 0,
    untracked_count: 0,
    ...overrides,
  }) as RepoBranchStatus;

describe('summarizeRepoReset', () => {
  it('needs no reset when every repo is still at its pre-run commit', () => {
    const s = summarizeRepoReset([repoState('r1', 'aaa')], [status('r1')]);
    expect(s).toMatchObject({
      needGitReset: false,
      canGitReset: false,
      anyDirty: false,
    });
    expect(s.repoInfo[0].repoName).toBe('name-r1');
  });

  it('can reset a clean repo that has moved on', () => {
    const s = summarizeRepoReset(
      [repoState('r1', 'aaa'), repoState('r2', 'old')],
      [status('r1'), status('r2', { head_oid: 'new' })]
    );
    expect(s).toMatchObject({ needGitReset: true, canGitReset: true });
  });

  it('needs, but cannot safely do, a reset with uncommitted changes', () => {
    const s = summarizeRepoReset(
      [repoState('r1', 'aaa'), repoState('r2', 'bbb')],
      [
        status('r1', {
          has_uncommitted_changes: true,
          uncommitted_count: 2,
          untracked_count: 1,
        }),
        status('r2', {
          head_oid: 'bbb',
          has_uncommitted_changes: true,
          uncommitted_count: 3,
          untracked_count: null,
        }),
      ]
    );
    expect(s).toMatchObject({
      needGitReset: true,
      canGitReset: false,
      anyDirty: true,
      totalUncommitted: 5,
      totalUntracked: 1,
    });
  });

  it('skips repos with no recorded pre-run commit', () => {
    const s = summarizeRepoReset(
      [repoState('r1', null)],
      [status('r1', { head_oid: 'zzz' })]
    );
    expect(s.needGitReset).toBe(false);
  });

  it('falls back to the repo id when the branch status is missing', () => {
    const s = summarizeRepoReset([repoState('r9', 'abc')], undefined);
    expect(s.repoInfo[0]).toMatchObject({
      repoName: 'r9',
      headOid: null,
      hasUncommitted: false,
    });
    // An unknown HEAD differs from the target, so a reset is offered.
    expect(s.canGitReset).toBe(true);
  });
});
