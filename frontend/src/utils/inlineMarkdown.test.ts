import { describe, expect, it } from 'vitest';
import { isSafeHref, parseInlineMarkdown } from './inlineMarkdown';

describe('parseInlineMarkdown', () => {
  it('leaves plain text as a single token', () => {
    expect(parseInlineMarkdown('Investigating the flaky test')).toEqual([
      { type: 'text', text: 'Investigating the flaky test' },
    ]);
  });

  it('turns a markdown link to a PR into a link', () => {
    expect(
      parseInlineMarkdown(
        'PR open: [#123](https://github.com/org/repo/pull/123), CI green'
      )
    ).toEqual([
      { type: 'text', text: 'PR open: ' },
      {
        type: 'link',
        text: '#123',
        href: 'https://github.com/org/repo/pull/123',
      },
      { type: 'text', text: ', CI green' },
    ]);
  });

  it('links bare URLs without swallowing trailing punctuation', () => {
    expect(
      parseInlineMarkdown(
        'See https://github.com/org/repo/pull/7. Then (https://x.dev/a).'
      )
    ).toEqual([
      { type: 'text', text: 'See ' },
      {
        type: 'link',
        text: 'https://github.com/org/repo/pull/7',
        href: 'https://github.com/org/repo/pull/7',
      },
      { type: 'text', text: '. Then (' },
      { type: 'link', text: 'https://x.dev/a', href: 'https://x.dev/a' },
      { type: 'text', text: ').' },
    ]);
  });

  it('keeps unsafe link targets as literal text', () => {
    expect(parseInlineMarkdown('[click](javascript:alert(1)) now')).toEqual([
      { type: 'text', text: '[click](javascript:alert(1)) now' },
    ]);
  });

  it('parses bold, italic and code', () => {
    expect(
      parseInlineMarkdown('**Blocked**: needs `DB_URL`, *maybe* _today_')
    ).toEqual([
      { type: 'bold', text: 'Blocked' },
      { type: 'text', text: ': needs ' },
      { type: 'code', text: 'DB_URL' },
      { type: 'text', text: ', ' },
      { type: 'italic', text: 'maybe' },
      { type: 'text', text: ' ' },
      { type: 'italic', text: 'today' },
    ]);
  });

  it('does not italicise snake_case or arithmetic', () => {
    expect(parseInlineMarkdown('set_status_summary and 2 * 3 * 4')).toEqual([
      { type: 'text', text: 'set_status_summary and 2 * 3 * 4' },
    ]);
  });

  it('does not treat a URL inside a code span as a link', () => {
    expect(parseInlineMarkdown('`curl https://x.dev`')).toEqual([
      { type: 'code', text: 'curl https://x.dev' },
    ]);
  });

  it('keeps newlines in text', () => {
    expect(parseInlineMarkdown('line one\nline two')).toEqual([
      { type: 'text', text: 'line one\nline two' },
    ]);
  });
});

describe('isSafeHref', () => {
  it('allows only http and https', () => {
    expect(isSafeHref('https://github.com')).toBe(true);
    expect(isSafeHref('http://localhost:3000/x')).toBe(true);
    expect(isSafeHref('javascript:alert(1)')).toBe(false);
    expect(isSafeHref('data:text/html,hi')).toBe(false);
    expect(isSafeHref('/relative')).toBe(false);
  });
});
