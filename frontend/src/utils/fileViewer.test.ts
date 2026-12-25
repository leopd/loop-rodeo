import { describe, expect, it } from 'vitest';
import {
  isViewablePath,
  quickOpenItems,
  localFileFromHref,
  viewablePathInCode,
  viewFileUrl,
  workspaceFileUrl,
} from './fileViewer';

describe('workspaceFileUrl', () => {
  it('encodes each segment and keeps the slashes', () => {
    expect(workspaceFileUrl('a1', 'repo/my docs/#1.md')).toBe(
      '/api/task-attempts/a1/files/repo/my%20docs/%231.md'
    );
    expect(workspaceFileUrl('a1', '/repo/x.html')).toBe(
      '/api/task-attempts/a1/files/repo/x.html'
    );
  });
});

describe('viewFileUrl', () => {
  it('passes the path as written in the query', () => {
    expect(viewFileUrl('a1', '/abs/path a.md')).toBe(
      '/api/task-attempts/a1/view-file?path=%2Fabs%2Fpath%20a.md'
    );
  });
});

describe('localFileFromHref', () => {
  it('accepts relative, absolute and file:// paths', () => {
    expect(localFileFromHref('docs/report.md')).toBe('docs/report.md');
    expect(localFileFromHref('./a.html#section')).toBe('./a.html');
    expect(localFileFromHref('../x/y.md?raw')).toBe('../x/y.md');
    expect(localFileFromHref('/var/tmp/ws/a%20b.md')).toBe(
      '/var/tmp/ws/a b.md'
    );
    expect(localFileFromHref('file:///var/tmp/ws/a.md')).toBe(
      '/var/tmp/ws/a.md'
    );
  });

  it('leaves web links, anchors and other schemes alone', () => {
    for (const href of [
      'https://example.com/a.md',
      'http://localhost:3000',
      'mailto:a@b.c',
      'javascript:alert(1)',
      '#heading',
      '//cdn.example.com/x.js',
      '',
      null,
      undefined,
    ]) {
      expect(localFileFromHref(href)).toBeNull();
    }
  });
});

describe('viewablePathInCode', () => {
  it('finds viewable file paths, dropping a line suffix', () => {
    expect(viewablePathInCode('docs/report.md')).toBe('docs/report.md');
    expect(viewablePathInCode(' out/index.HTML ')).toBe('out/index.HTML');
    expect(viewablePathInCode('README.md:12')).toBe('README.md');
    expect(viewablePathInCode('/abs/chart.svg:3:4')).toBe('/abs/chart.svg');
  });

  it('ignores code, other file types and URLs', () => {
    for (const text of [
      'src/main.rs',
      'cat docs/report.md',
      'pnpm run check',
      'https://example.com/a.md',
      '.md',
      'md',
      '',
    ]) {
      expect(viewablePathInCode(text)).toBeNull();
    }
  });
});

describe('isViewablePath', () => {
  it('goes by extension', () => {
    expect(isViewablePath('repo/a.markdown')).toBe(true);
    expect(isViewablePath('repo/a.pdf')).toBe(true);
    expect(isViewablePath('repo/a.tsx')).toBe(false);
    expect(isViewablePath('repo/Makefile')).toBe(false);
  });
});

describe('quickOpenItems', () => {
  it('lists results, then the typed path when it looks like one', () => {
    expect(quickOpenItems('a1', 'dist/report.html', ['repo/a.md'])).toEqual([
      {
        label: 'repo/a.md',
        url: '/api/task-attempts/a1/files/repo/a.md',
        typed: false,
      },
      {
        label: 'dist/report.html',
        url: '/api/task-attempts/a1/view-file?path=dist%2Freport.html',
        typed: true,
      },
    ]);
  });

  it('offers no typed entry for words or an exact result', () => {
    expect(quickOpenItems('a1', 'report', ['repo/report.md'])).toHaveLength(1);
    expect(quickOpenItems('a1', 'my report.md', [])).toHaveLength(0);
    expect(
      quickOpenItems('a1', 'repo/report.md', ['repo/report.md'])
    ).toHaveLength(1);
  });
});
