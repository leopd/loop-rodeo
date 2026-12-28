import { describe, expect, it } from 'vitest';

import {
  filterSlashCommands,
  matchSlashCommandTrigger,
} from './slash-command-search';

const commands = ['review', 'compact', 'pr-review', 'clear', 'Reset'].map(
  (name) => ({ name })
);
const names = (q: string) =>
  filterSlashCommands(commands, q).map((c) => c.name);

describe('matchSlashCommandTrigger', () => {
  it('matches a slash at the start, after optional leading whitespace', () => {
    expect(matchSlashCommandTrigger('/rev')).toEqual({
      leadOffset: 0,
      matchingString: 'rev',
      replaceableString: '/rev',
    });
    expect(matchSlashCommandTrigger('  /')).toEqual({
      leadOffset: 2,
      matchingString: '',
      replaceableString: '/',
    });
  });

  it('does not match mid-text, after a space, or in a path', () => {
    expect(matchSlashCommandTrigger('see /rev')).toBeNull();
    expect(matchSlashCommandTrigger('/review now')).toBeNull();
    expect(matchSlashCommandTrigger('/src/main')).toBeNull();
  });
});

describe('filterSlashCommands', () => {
  it('returns everything, in order, for a blank query', () => {
    expect(names('')).toEqual(commands.map((c) => c.name));
    expect(names('  ')).toEqual(commands.map((c) => c.name));
  });

  it('ranks prefix matches before substring matches, case-insensitively', () => {
    expect(names('RE')).toEqual(['review', 'Reset', 'pr-review']);
    expect(names('c')).toEqual(['compact', 'clear']);
    expect(names('zzz')).toEqual([]);
  });
});
