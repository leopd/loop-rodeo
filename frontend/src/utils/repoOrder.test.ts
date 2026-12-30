import { describe, expect, it } from 'vitest';
import type { Diff } from 'shared/types';
import { moveById, sortDiffsByRepoOrder } from './repoOrder';

const items = (...ids: string[]) => ids.map((id) => ({ id }));
const ids = (list: { id: string }[]) => list.map((i) => i.id);

describe('moveById', () => {
  it('moves an item up', () => {
    expect(ids(moveById(items('a', 'b', 'c'), 'c', -1))).toEqual([
      'a',
      'c',
      'b',
    ]);
  });

  it('moves an item down', () => {
    expect(ids(moveById(items('a', 'b', 'c'), 'a', 1))).toEqual([
      'b',
      'a',
      'c',
    ]);
  });

  it('returns the same array when the move would leave the list', () => {
    const list = items('a', 'b');
    expect(moveById(list, 'a', -1)).toBe(list);
    expect(moveById(list, 'b', 1)).toBe(list);
  });

  it('returns the same array for an unknown id', () => {
    const list = items('a', 'b');
    expect(moveById(list, 'zzz', 1)).toBe(list);
  });

  it('does not modify its input', () => {
    const list = items('a', 'b');
    moveById(list, 'a', 1);
    expect(ids(list)).toEqual(['a', 'b']);
  });
});

describe('sortDiffsByRepoOrder', () => {
  const diff = (path: string, repoId: string | null) =>
    ({ newPath: path, repoId }) as Diff;
  const paths = (diffs: Diff[]) => diffs.map((d) => d.newPath);

  it('groups diffs by repo in the given order, keeping file order', () => {
    const diffs = [
      diff('b1', 'b'),
      diff('a1', 'a'),
      diff('b2', 'b'),
      diff('a2', 'a'),
    ];
    expect(paths(sortDiffsByRepoOrder(diffs, ['a', 'b']))).toEqual([
      'a1',
      'a2',
      'b1',
      'b2',
    ]);
  });

  it('puts diffs of unknown or missing repos last', () => {
    const diffs = [diff('x', 'gone'), diff('n', null), diff('a1', 'a')];
    expect(paths(sortDiffsByRepoOrder(diffs, ['a']))).toEqual(['a1', 'x', 'n']);
  });

  it('keeps the stream order when the repo order is unknown', () => {
    const diffs = [diff('b1', 'b'), diff('a1', 'a')];
    expect(paths(sortDiffsByRepoOrder(diffs, []))).toEqual(['b1', 'a1']);
  });
});
