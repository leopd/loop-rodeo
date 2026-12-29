import { describe, expect, it } from 'vitest';
import { branchPrefixErrorKey } from './branchPrefix';

const err = (name: string) =>
  `settings.general.git.branchPrefix.errors.${name}`;

describe('branchPrefixErrorKey', () => {
  it.each(['', 'lr', 'leo', 'feature-x', 'a.b', 'v1_2'])(
    'accepts %j',
    (prefix) => {
      expect(branchPrefixErrorKey(prefix)).toBeNull();
    }
  );

  it.each([
    ['lr/', 'slash'],
    ['a/b', 'slash'],
    ['.lr', 'startsWithDot'],
    ['lr.', 'endsWithDot'],
    ['lr.lock', 'endsWithDot'],
    ['a..b', 'invalidSequence'],
    ['a@{b', 'invalidSequence'],
    ['a b', 'invalidChars'],
    ['a\tb', 'invalidChars'],
    ['a~b', 'invalidChars'],
    ['a^b', 'invalidChars'],
    ['a:b', 'invalidChars'],
    ['a?b', 'invalidChars'],
    ['a*b', 'invalidChars'],
    ['a[b', 'invalidChars'],
    ['a\\b', 'invalidChars'],
    ['a\u0001b', 'controlChars'],
    ['a\u007fb', 'controlChars'],
  ])('rejects %j as %s', (prefix, reason) => {
    expect(branchPrefixErrorKey(prefix)).toBe(err(reason));
  });

  it('reports the first rule broken', () => {
    // Both starts with a dot and contains a slash; slash is checked first.
    expect(branchPrefixErrorKey('./x')).toBe(err('slash'));
  });
});
