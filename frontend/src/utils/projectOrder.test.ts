import { describe, expect, it } from 'vitest';
import type { Project } from 'shared/types';

import { applyOrder, moveId, sameOrder, sortProjects } from './projectOrder';

function project(
  id: string,
  sort_order: number,
  created_at = '2025-01-01T00:00:00Z'
): Project {
  return {
    id,
    name: id,
    default_agent_working_dir: null,
    agent_prompt: null,
    remote_project_id: null,
    created_at: created_at as unknown as Date,
    updated_at: created_at as unknown as Date,
    sort_order,
  };
}

const ids = (projects: Project[]) => projects.map((p) => p.id);

describe('sortProjects', () => {
  it('orders by ascending sort_order', () => {
    const sorted = sortProjects([
      project('c', 2),
      project('a', 0),
      project('b', 1),
    ]);

    expect(ids(sorted)).toEqual(['a', 'b', 'c']);
  });

  it('handles the negative orders new projects get', () => {
    const sorted = sortProjects([project('a', 0), project('new', -1)]);

    expect(ids(sorted)).toEqual(['new', 'a']);
  });

  it('ignores creation date when sort_order differs', () => {
    const sorted = sortProjects([
      project('newer', 1, '2025-06-01T00:00:00Z'),
      project('older', 0, '2024-01-01T00:00:00Z'),
    ]);

    expect(ids(sorted)).toEqual(['older', 'newer']);
  });

  it('puts the newest first on a sort_order tie', () => {
    const sorted = sortProjects([
      project('older', 0, '2024-01-01T00:00:00Z'),
      project('newer', 0, '2025-06-01T00:00:00Z'),
    ]);

    expect(ids(sorted)).toEqual(['newer', 'older']);
  });

  it('does not mutate its input', () => {
    const input = [project('b', 1), project('a', 0)];

    sortProjects(input);

    expect(ids(input)).toEqual(['b', 'a']);
  });
});

describe('applyOrder', () => {
  const a = project('a', 0);
  const b = project('b', 1);
  const c = project('c', 2);

  it('lays projects out in the given order', () => {
    expect(ids(applyOrder([a, b, c], ['c', 'a', 'b']))).toEqual([
      'c',
      'a',
      'b',
    ]);
  });

  it('puts projects missing from the order first, keeping their order', () => {
    const fresh1 = project('fresh1', -2);
    const fresh2 = project('fresh2', -1);

    expect(ids(applyOrder([fresh1, fresh2, a, b], ['b', 'a']))).toEqual([
      'fresh1',
      'fresh2',
      'b',
      'a',
    ]);
  });

  it('drops ids that no longer have a project', () => {
    expect(ids(applyOrder([a, c], ['c', 'deleted', 'a']))).toEqual(['c', 'a']);
  });

  it('returns the projects as given for an empty order', () => {
    expect(ids(applyOrder([b, a], []))).toEqual(['b', 'a']);
  });
});

describe('moveId', () => {
  const list = ['a', 'b', 'c', 'd'];

  it('moves an item later', () => {
    expect(moveId(list, 'a', 'c')).toEqual(['b', 'c', 'a', 'd']);
  });

  it('moves an item earlier', () => {
    expect(moveId(list, 'd', 'b')).toEqual(['a', 'd', 'b', 'c']);
  });

  it('moves to the very start and end', () => {
    expect(moveId(list, 'c', 'a')).toEqual(['c', 'a', 'b', 'd']);
    expect(moveId(list, 'b', 'd')).toEqual(['a', 'c', 'd', 'b']);
  });

  it('swaps neighbours', () => {
    expect(moveId(list, 'b', 'c')).toEqual(['a', 'c', 'b', 'd']);
  });

  it('returns the same array when dropped on itself', () => {
    expect(moveId(list, 'b', 'b')).toBe(list);
  });

  it('returns the same array for unknown ids', () => {
    expect(moveId(list, 'zz', 'a')).toBe(list);
    expect(moveId(list, 'a', 'zz')).toBe(list);
  });

  it('does not mutate its input', () => {
    const input = ['a', 'b'];

    moveId(input, 'a', 'b');

    expect(input).toEqual(['a', 'b']);
  });
});

describe('sameOrder', () => {
  it('is true for identical sequences', () => {
    expect(sameOrder(['a', 'b'], ['a', 'b'])).toBe(true);
    expect(sameOrder([], [])).toBe(true);
  });

  it('is false for a different order or length', () => {
    expect(sameOrder(['a', 'b'], ['b', 'a'])).toBe(false);
    expect(sameOrder(['a'], ['a', 'b'])).toBe(false);
  });
});
