import { describe, expect, it } from 'vitest';
import type { Tag } from 'shared/types';
import type { SearchResultItem } from '@/lib/searchTagsAndFiles';

import {
  MAX_FILE_RESULTS,
  getMatchingDiffFiles,
  matchFileTagTrigger,
  mergeFileTagResults,
} from './file-tag-search';

function tag(name: string): SearchResultItem {
  const t: Tag = {
    id: `id-${name}`,
    tag_name: name,
    content: `content of ${name}`,
    created_at: '',
    updated_at: '',
  };
  return { type: 'tag', tag: t };
}

function serverFile(path: string): SearchResultItem {
  return {
    type: 'file',
    file: {
      path,
      name: path.split('/').pop()!,
      is_file: true,
      match_type: 'FileName',
      score: BigInt(1),
    },
  };
}

const paths = (items: SearchResultItem[]) =>
  items.map((i) => (i.type === 'tag' ? `#${i.tag!.tag_name}` : i.file!.path));

describe('matchFileTagTrigger', () => {
  it('matches @ at the start or after whitespace', () => {
    expect(matchFileTagTrigger('@mai')).toEqual({
      leadOffset: 0,
      matchingString: 'mai',
      replaceableString: '@mai',
    });
    expect(matchFileTagTrigger('see\n@src/ma')).toEqual({
      leadOffset: 4,
      matchingString: 'src/ma',
      replaceableString: '@src/ma',
    });
  });

  it('opens on a bare @ with an empty query', () => {
    expect(matchFileTagTrigger('look @')).toEqual({
      leadOffset: 5,
      matchingString: '',
      replaceableString: '@',
    });
  });

  it('ignores @ inside a word, after a space, or doubled', () => {
    expect(matchFileTagTrigger('me@example')).toBeNull();
    expect(matchFileTagTrigger('@main.ts done')).toBeNull();
    expect(matchFileTagTrigger('@@x')).toBeNull();
    expect(matchFileTagTrigger('no trigger')).toBeNull();
  });
});

describe('getMatchingDiffFiles', () => {
  const diff = new Set(['src/Main.ts', 'src/lib/util.ts', 'docs/readme.md']);

  it('returns nothing for an empty query', () => {
    expect(getMatchingDiffFiles('', diff)).toEqual([]);
  });

  it('matches the file name or the full path, case-insensitively', () => {
    const results = getMatchingDiffFiles('MAIN', diff);
    expect(results.map((r) => [r.path, r.name, r.match_type])).toEqual([
      ['src/Main.ts', 'Main.ts', 'FileName'],
    ]);

    const byDir = getMatchingDiffFiles('src/', diff);
    expect(byDir.map((r) => [r.path, r.match_type])).toEqual([
      ['src/Main.ts', 'FullPath'],
      ['src/lib/util.ts', 'FullPath'],
    ]);
  });
});

describe('mergeFileTagResults', () => {
  it('lists tags, then diff files, then server files', () => {
    const local = getMatchingDiffFiles('a', new Set(['local/a.ts']));
    const merged = mergeFileTagResults(
      [serverFile('server/a.ts'), tag('alpha')],
      local
    );
    expect(paths(merged)).toEqual(['#alpha', 'local/a.ts', 'server/a.ts']);
  });

  it('drops server files already listed from the diff', () => {
    const local = getMatchingDiffFiles('a', new Set(['src/a.ts']));
    const merged = mergeFileTagResults(
      [serverFile('src/a.ts'), serverFile('src/b/a.ts')],
      local
    );
    expect(paths(merged)).toEqual(['src/a.ts', 'src/b/a.ts']);
    // The kept copy is the diff one.
    expect(merged[0].file!.score).toBe(BigInt(Number.MAX_SAFE_INTEGER));
  });

  it('caps files at MAX_FILE_RESULTS, diff files first, tags uncapped', () => {
    const many = (prefix: string, n: number) =>
      Array.from({ length: n }, (_, i) => `${prefix}/${i}.ts`);
    const local = getMatchingDiffFiles('.ts', new Set(many('local', 4)));
    const server = many('server', 20).map(serverFile);
    const tags = Array.from({ length: 12 }, (_, i) => tag(`t${i}`));

    const merged = mergeFileTagResults([...tags, ...server], local);
    const files = merged.filter((m) => m.type === 'file');
    expect(merged.filter((m) => m.type === 'tag')).toHaveLength(12);
    expect(files).toHaveLength(MAX_FILE_RESULTS);
    expect(paths(files).slice(0, 5)).toEqual([
      'local/0.ts',
      'local/1.ts',
      'local/2.ts',
      'local/3.ts',
      'server/0.ts',
    ]);

    const onlyLocal = mergeFileTagResults(
      server,
      getMatchingDiffFiles('.ts', new Set(many('local', 15)))
    );
    expect(paths(onlyLocal)).toEqual(many('local', 10));
  });
});
